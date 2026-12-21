#if WITH_DEV_AUTOMATION_TESTS
#include "ViewerSession.h"
#include "ViewerController.h"
#include "Camera/PlayerCameraManager.h"
#include "Engine/Engine.h"
#include "Engine/GameViewportClient.h"
#include "Engine/World.h"
#include "UnrealClient.h"
#include "GenericPlatform/GenericPlatformHttp.h"
#include "HAL/FileManager.h"
#include "Misc/AutomationTest.h"
#include "Misc/CommandLine.h"
#include "Misc/FileHelper.h"
#include "Misc/Parse.h"
#include "Misc/Paths.h"
#include "Serialization/JsonReader.h"
#include "Serialization/JsonSerializer.h"

namespace
{
// Only the HTTP transport is replaced. Keep replies deferred so the normal
// request queue, diagram resolution and navigation history all run in Unreal.
class FRecordedSession final : public CT::FSession
{
    TArray<TPair<FString, FReply>> Requests;

    void Request(const FString& Url, FReply Reply, const FString&) override
    {
        Requests.Emplace(Url, MoveTemp(Reply));
    }

public:
    FRecordedSession() : FSession(TEXT("http://127.0.0.1:1")) {}

    bool Deliver(const CT::FJson& Case, FString& Error)
    {
        const auto Doc = CT::Object(Case, TEXT("doc"));
        const FString Prefix = TEXT("/api/layout?limit=256&scope=");
        FString Main = Prefix + FGenericPlatformHttp::UrlEncode(CT::Text(Doc, TEXT("scope"))) + TEXT("&interior=true");
        const FString Cursor = CT::Text(Case, TEXT("cursor"));
        if (!Cursor.IsEmpty()) Main += TEXT("&cursor=") + FGenericPlatformHttp::UrlEncode(Cursor);
        if (Requests.Num() != 1 || Requests[0].Key != Main)
        {
            Error = TEXT("Did not request ") + Main;
            return false;
        }
        while (!Requests.IsEmpty())
        {
            auto Job = Requests.Pop();
            CT::FJson Reply = Job.Key == Main ? Doc : CT::Object(CT::Object(Case, TEXT("aux")),
                *FGenericPlatformHttp::UrlDecode(Job.Key.Mid(Prefix.Len())));
            if (!Reply)
            {
                Error = TEXT("Unrecorded request ") + Job.Key;
                return false;
            }
            Job.Value(Reply, {});
        }
        Error = Status;
        return Idle() && Status.IsEmpty();
    }
};

// A scene containing only cabinet frames can look nonempty and still
// have lost an entire row of devices during background diagram resolution.
static FString MissingEquipment(const CT::FPage& Scene)
{
    const auto& Layouts = CT::Items(Scene.Interior, TEXT("rack_layouts"));
    if (Layouts.IsEmpty()) return {};
    TSet<FString> Visible;
    for (const auto& Part : Scene.Parts) Visible.Add(Part.Id);
    for (const auto& Entry : Layouts)
    {
        const auto Layout = Entry->AsObject();
        const FString Rack = CT::Text(Layout, TEXT("address"));
        if (!Visible.Contains(Rack)) continue; // Outside this child window.
        const auto Records = CT::Object(Layout, TEXT("records"));
        for (const TCHAR* Key : {TEXT("devices"), TEXT("panels"), TEXT("rack_equipment"), TEXT("unplaced_devices")})
        {
            for (const auto& Item : CT::Items(Records, Key))
            {
                const auto Row = Item->AsObject();
                const FString Id = CT::Join(Rack, CT::Text(Row,
                    FCString::Strcmp(Key, TEXT("panels")) == 0 ? TEXT("id") : TEXT("path")));
                if (!Visible.Contains(Id)) return Id;
            }
        }
    }
    return {};
}

// Optional GPU pass. Keep every assembled window, and map each part to a
// render of its exact isolated geometry. Translation and rotation are reset
// by Isolate, so repeated instances can share that render within a design.
struct FVisualCases
{
    FString Directory;
    TArray<CT::FPage> Frames;
    TMap<FString, int32> Shapes;
    TArray<FString> Index;

    void Add(const FString& Name, const FRecordedSession& Session)
    {
        const auto& Page = Session.Scene;
        const int32 Assembly = Frames.Add(Page);
        Frames.Last().Interior.Reset();
        for (const auto& Part : Page.Parts)
        {
            auto Single = Page.Isolate(Part);
            Single.Interior.Reset();
            const auto& P = Single.Parts[0];
            const FString Key = FString::Printf(TEXT("%s|%s|%s|%d|%d|%.17g|%.17g|%.17g"),
                *P.Kind, *P.Role, *P.Body, Single.bFacility, P.Symbol(), P.Size.X, P.Size.Y, P.Size.Z);
            int32& Frame = Shapes.FindOrAdd(Key, INDEX_NONE);
            if (Frame == INDEX_NONE) Frame = Frames.Add(MoveTemp(Single));
            Index.Add(FString::Printf(TEXT("%s\t%d\t%d\t%s\t%lld\t%s\t%s"), *Name, Assembly, Frame,
                *Session.Here.Scope, Session.Here.Offset, *Part.Role, *Part.Id));
        }
    }
};

class FCaptureCorpus final : public IAutomationLatentCommand
{
    FAutomationTestBase* Test;
    TSharedPtr<FVisualCases> Cases;
    int32 Frame = 0;
    int32 Phase = 0;
    double Ready = 0;
public:
    FCaptureCorpus(FAutomationTestBase* InTest, TSharedPtr<FVisualCases> InCases)
        : Test(InTest), Cases(MoveTemp(InCases)) {}

    bool Update() override
    {
        if (FScreenshotRequest::IsScreenshotRequested()) return false;
        UGameViewportClient* View = GEngine->GameViewport;
        if (!View || !View->GetWorld()) return false;
        auto* Controller = Cast<AViewerController>(View->GetWorld()->GetFirstPlayerController());
        if (!Controller || !Controller->Session()) return false;
        auto& Model = *Controller->Session();
        if (Frame >= Cases->Frames.Num())
        {
            Test->TestTrue(TEXT("Write visual coverage"), FFileHelper::SaveStringArrayToFile(
                Cases->Index, *(Cases->Directory / TEXT("frames.tsv")), FFileHelper::EEncodingOptions::ForceUTF8WithoutBOM));
            Test->AddInfo(FString::Printf(TEXT("Captured %d GPU frames"), Frame));
            return true;
        }
        if (Phase == 0)
        {
            Model.Status.Reset();
            Model.Selected.Reset();
            Model.Scene = MoveTemp(Cases->Frames[Frame]);
            ++Model.SceneRevision;
            Phase = 1;
            return false;
        }
        if (Phase == 1)
        {
            if (!Model.Status.IsEmpty())
            {
                Test->AddError(Model.Status);
                return true;
            }
            Controller->Home();
            Controller->PlayerCameraManager->SetGameCameraCutThisFrame();
            if (Frame == 0) Ready = FPlatformTime::Seconds() + 1.5;
            Phase = 2;
            return false;
        }
        if (FPlatformTime::Seconds() < Ready) return false;
        // Omit Slate, selection outlines and text from the image evidence.
        const FString Path = Cases->Directory / FString::Printf(TEXT("%05d.png"), Frame++);
        FScreenshotRequest::RequestScreenshot(Path, false, false);
        Phase = 0;
        return false;
    }
};
}

IMPLEMENT_SIMPLE_AUTOMATION_TEST(FViewerCorpusTest, "CompuTwin.Live.Corpus",
    EAutomationTestFlags::ClientContext | EAutomationTestFlags::EngineFilter)

bool FViewerCorpusTest::RunTest(const FString&)
{
    FString Directory;
    FParse::Value(FCommandLine::Get(), TEXT("CTCorpus="), Directory);
    TArray<FString> Files;
    if (!Directory.IsEmpty())
        IFileManager::Get().FindFiles(Files, *(Directory / TEXT("*.jsonl")), true, false);
    if (!TestFalse(TEXT("Expected recorded designs in -CTCorpus"), Files.IsEmpty())) return false;
    Files.Sort();
    auto Visuals = MakeShared<FVisualCases>();
    FParse::Value(FCommandLine::Get(), TEXT("CTFrames="), Visuals->Directory);

    int32 Windows = 0, Transitions = 0;
    for (const auto& Name : Files)
    {
        Visuals->Shapes.Reset();
        TMap<FString, TSharedPtr<FRecordedSession>> Pending;
        bool bRoot = false;
        FString Failure;
        const bool bRead = FFileHelper::LoadFileToStringWithLineVisitor(*(Directory / Name), [&](FStringView Line)
        {
            if (!Failure.IsEmpty() || Line.IsEmpty()) return;
            CT::FJson Case;
            if (!FJsonSerializer::Deserialize(TJsonReaderFactory<>::Create(FString(Line)), Case))
            {
                Failure = TEXT("Bad recording");
                return;
            }
            const auto Doc = CT::Object(Case, TEXT("doc"));
            const FString Scope = CT::Text(Doc, TEXT("scope"));
            const FString Cursor = CT::Text(Case, TEXT("cursor"));
            const int64 Children = int64(CT::Number(Case, TEXT("children")));
            for (const auto& Value : CT::Items(Case, TEXT("offsets")))
            {
                const int64 Offset = int64(Value->AsNumber());
                const bool bFromParent = !Scope.IsEmpty() && !Offset && Cursor.IsEmpty();
                TSharedPtr<FRecordedSession> Session;
                if (bFromParent)
                {
                    if (!Pending.RemoveAndCopyValue(Scope, Session))
                    {
                        Failure = TEXT("No parent opened ") + Scope;
                        return;
                    }
                    ++Transitions;
                }
                else
                {
                    if (Scope.IsEmpty() && !Offset && Cursor.IsEmpty()) bRoot = true;
                    Session = MakeShared<FRecordedSession>();
                    Session->Open({Scope, Offset, Cursor}, false);
                }
                FString Error;
                if (!Session->Deliver(Case, Error))
                {
                    Failure = Scope + TEXT("  ") + Error;
                    return;
                }
                ++Windows;
                const auto& Scene = Session->Scene;
                if (Session->Here.Scope != Scope || Scene.Children != Children ||
                    Scene.Branches.Num() != FMath::Min<int64>(CT::Window, Children - Offset) ||
                    !Scene.Parts.ContainsByPredicate([](const CT::FPart& P) { return P.Placed(); }) ||
                    Scene.Next != CT::Text(CT::Object(Doc, TEXT("page")), TEXT("next_cursor")))
                {
                    Failure = FString::Printf(TEXT("Empty or incomplete scene at '%s' offset %lld"), *Scope, Offset);
                    return;
                }
                const FString Missing = MissingEquipment(Scene);
                if (!Missing.IsEmpty())
                {
                    Failure = Scope + TEXT(" missing cabinet equipment ") + Missing;
                    return;
                }
                if (!Visuals->Directory.IsEmpty()) Visuals->Add(Name, *Session);
                if (Cursor.IsEmpty()) for (const auto& Target : CT::Items(Case, TEXT("targets")))
                {
                    const int64 Index = int64(CT::Number(Target->AsObject(), TEXT("index"))) - Offset;
                    if (!Scene.Branches.IsValidIndex(Index)) continue;
                    const FString Id = CT::Text(Target->AsObject(), TEXT("id"));
                    if (Scene.Branches[Index].Id != Id || !Session->CanEnter(Id))
                    {
                        Failure = TEXT("Inaccessible child ") + Id;
                        return;
                    }
                    // Each child starts with the parent's actual scene. Issue
                    // navigation now and deliver its recorded response later.
                    auto Child = MakeShared<FRecordedSession>();
                    Child->Here = Session->Here;
                    Child->Scene = Scene;
                    Child->Enter(Id);
                    Pending.Add(Id, MoveTemp(Child));
                }
                if (bFromParent)
                {
                    const FString Parent = Scene.Crumbs.Num() > 1 ? Scene.Crumbs.Last(1).Id : FString();
                    Session->Back();
                    if (Session->Here.Scope != Parent)
                    {
                        Failure = TEXT("Incorrect parent after Back from ") + Scope;
                        return;
                    }
                }
            }
        });
        if (!bRead || !Failure.IsEmpty() || !bRoot || !Pending.IsEmpty())
            AddError(Name + TEXT("  ") + (Failure.IsEmpty() ? TEXT("Incomplete traversal") : Failure));
    }
    AddInfo(FString::Printf(TEXT("Replayed %d designs, %d windows, %d transitions"), Files.Num(), Windows, Transitions));
    if (!Visuals->Directory.IsEmpty() && !HasAnyErrors())
    {
        ADD_LATENT_AUTOMATION_COMMAND(FCaptureCorpus(this, Visuals));
    }
    return !HasAnyErrors();
}
#endif
