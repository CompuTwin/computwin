#include "ViewerSession.h"
#include "HttpModule.h"
#include "Interfaces/IHttpResponse.h"
#include "GenericPlatform/GenericPlatformHttp.h"
#include "Serialization/JsonReader.h"
#include "Serialization/JsonSerializer.h"
#include "Serialization/JsonWriter.h"

namespace CT
{
static FString Escape(const FString& Path)
{
    return FGenericPlatformHttp::UrlEncode(Path);
}

FSession::~FSession()
{
    Cancel();
}

void FSession::Cancel()
{
    for (const FHttpRequestPtr& Req : Active)
    {
        Req->OnProcessRequestComplete().Unbind();
        Req->CancelRequest();
    }
    Active.Reset();
    Queue.Reset();
    Running = 0;
}

void FSession::Request(const FString& Pathname, FReply Reply, const FString& Payload)
{
    if (!IsLocalApi(Api))
    {
        Reply(nullptr, TEXT("Expected a loopback viewer API."));
        return;
    }
    FHttpRequestRef Req = FHttpModule::Get().CreateRequest();
    Req->SetURL(Api + Pathname);
    Req->SetHeader(TEXT("Accept"), TEXT("application/json"));
    Req->SetTimeout(30);
    Req->SetVerb(Payload.IsEmpty() ? TEXT("GET") : TEXT("POST"));
    if (!Payload.IsEmpty())
    {
        Req->SetHeader(TEXT("Content-Type"), TEXT("application/json"));
        Req->SetContentAsString(Payload);
    }
    Active.Add(Req);
    Req->OnProcessRequestComplete().BindLambda(
        [Weak = AsWeak(), Reply = MoveTemp(Reply)](FHttpRequestPtr Request, FHttpResponsePtr Response,
                                                  bool bSuccess)
        {
            TSharedPtr<FSession> Session = Weak.Pin();
            if (!Session || !Session->Active.RemoveSingleSwap(Request)) return;
            FJson Data;
            if (!bSuccess || !Response)
            {
                Reply(nullptr, TEXT("Lost connection to computwin view. Check the backend and reload."));
                return;
            }
            const auto Reader = TJsonReaderFactory<>::Create(Response->GetContentAsString());
            FJsonSerializer::Deserialize(Reader, Data);
            const int32 Code = Response->GetResponseCode();
            if (Code != 200 || !Data)
            {
                FString Error = Text(Data, TEXT("error"));
                if (Error.IsEmpty()) Error = FString::Printf(TEXT("Invalid viewer response (HTTP %d)"), Code);
                Reply(nullptr, Error);
                return;
            }
            Reply(Data, {});
        });
    if (!Req->ProcessRequest() && Active.Contains(Req))
        Req->OnProcessRequestComplete().ExecuteIfBound(Req, nullptr, false);
}

const FPart* FSession::Find(const FString& Id) const
{
    return Scene.Parts.FindByPredicate([&](const FPart& Part) { return Part.Id == Id; });
}

void FSession::Open(FLocation Location, bool bRemember, bool bFindOverview)
{
    if (bRemember) History.Add(Here);
    Cancel();
    // A row may own the cabinet while the rack placement owns its devices.
    // Carry only the selected cabinet through the transition.
    const FPart* Cabinet = Find(Location.Scope);
    Envelope.Reset();
    if (Cabinet && Cabinet->Kind == TEXT("rack")) Envelope = *Cabinet;
    AutoDepth = bFindOverview ? 8 : 0;
    Here = MoveTemp(Location);
    Scene = {};
    Select({});
    // Keep endpoints when navigating from the source rack to a different rack.
    // Cancelled requests must be restarted if both endpoints were already set.
    if (!From.IsEmpty() && !To.IsEmpty()) Trace(From, To);
    ++SceneRevision;
    bLoading = IsLocalApi(Api);
    bError = !bLoading;
    if (!bLoading)
    {
        Status = TEXT("Start with apps/unreal/view and a design, or attach to a loopback API.");
        return;
    }
    Status = TEXT("Reading model…");
    Queue.Add({Here, true, true});
    Pump();
}

void FSession::Back()
{
    if (!History.IsEmpty()) Open(History.Pop(), false);
}

bool FSession::CanEnter(const FString& Id) const
{
    if (bLoading || Id.IsEmpty() || Id == Here.Scope) return false;
    if (Scene.Branches.ContainsByPredicate([&](const FBranch& B) { return B.Id == Id; })) return true;
    const FPart* Part = Find(Id);
    return Part && (Part->Symbol() || Part->Kind == TEXT("rack") || Part->Kind == TEXT("device"));
}

void FSession::Enter(const FString& Id)
{
    if (CanEnter(Id)) Open({Id, 0, {}});
}

void FSession::Isolate(const FString& Id)
{
    const FPart* Part = Find(Id);
    if (!Part || bLoading || Scene.bIsolated) return;
    History.Add(Here);
    Here.Isolated = Id;
    Scene = Scene.Isolate(*Part);
    ++SceneRevision;
}

void FSession::Merge(FPage&& Page)
{
    for (FPart& Part : Page.Parts)
    {
        // The auto-opened rack's concrete row replaces its overview template.
        const int32 Index = Scene.Parts.IndexOfByPredicate([&](const FPart& P) { return P.Id == Part.Id; });
        if (Index == INDEX_NONE) Scene.Parts.Add(MoveTemp(Part));
        else Scene.Parts[Index] = MoveTemp(Part);
    }
    for (const FString& Id : Page.Resolve) Queue.Add({{Id, 0, {}}, false, false});
}

void FSession::Pump()
{
    // All completions run on the game thread. Cancel unbinds a previous
    // generation before navigation, including pending diagram resolutions.
    while (Running < 6 && !Queue.IsEmpty())
    {
        FJob Job = Queue.Pop();
        ++Running;
        const FLocation& Loc = Job.Location;
        FString Url = TEXT("/api/layout?limit=256&scope=") + Escape(Loc.Scope);
        if (Job.bMain) Url += TEXT("&interior=true");
        if (!Loc.Cursor.IsEmpty()) Url += TEXT("&cursor=") + Escape(Loc.Cursor);
        Request(Url, [this, Job](FJson Data, FString Error)
        {
            --Running;
            FPage Page;
            if (!Data || !Page.Read(Data, Job.Location.Scope, Job.Location.Offset, Job.bExpand, Error))
            {
                bError = true;
                Status = Error;
            }
            else
            {
                if (Job.bMain)
                {
                    if (AutoDepth > 0 && Page.Parts.IsEmpty() && Page.Resolve.IsEmpty()
                        && Page.Children == 1 && Page.Next.IsEmpty()
                        && Page.Branches[0].Below != TEXT("0") && Page.Branches[0].Id != Here.Scope)
                    {
                        --AutoDepth;
                        History.Add(Here);
                        Here = {Page.Branches[0].Id, 0, {}};
                        Queue.Add({Here, true, true});
                        Pump();
                        return;
                    }
                    if (Envelope) Scene.Parts.Add(Envelope.GetValue());
                    Scene.Instances = Page.Instances;
                    Scene.Cables = Page.Cables;
                    Scene.Children = Page.Children;
                    Scene.Next = Page.Next;
                    Scene.Branches = Page.Branches;
                    Scene.Interior = MoveTemp(Page.Interior);
                    Scene.Crumbs = MoveTemp(Page.Crumbs);
                    // Small designs open directly on the populated rack. Larger
                    // scopes keep cabinet instances until the user drills in.
                    TArray<FBranch> Racks = Page.Branches.FilterByPredicate(
                        [](const FBranch& Child) { return Child.Kind == TEXT("rack"); });
                    if (Racks.Num() == 1 && Page.Children <= Window && Here.Cursor.IsEmpty()
                        && !Page.LoadedRacks.Contains(Racks[0].Id))
                    {
                        Page.Resolve.Remove(Racks[0].Id);
                        Queue.Add({{Racks[0].Id, 0, {}}, false, true});
                    }
                }
                else if (!Page.Next.IsEmpty())
                {
                    // No unbounded background paging. The placement is itself
                    // navigable and has the usual record-page controls.
                    bError = true;
                    Status = TEXT("More records available. Open placement ") + Job.Location.Scope;
                }
                Merge(MoveTemp(Page));
            }
            Pump();
        });
    }
    if (Running || !Queue.IsEmpty() || !bLoading) return;
    // Direct links bypass the overview. The containing row can own the rack
    // record even when its contents are owned by the selected scope.
    if (!Here.Scope.IsEmpty() && !Find(Here.Scope) && Scene.Parts.ContainsByPredicate(
        [this](const FPart& Part) { return Part.Rack == Here.Scope; }))
    {
        int32 Slash;
        const FString Parent = Scene.Crumbs.Num() > 1 ? Scene.Crumbs.Last(1).Id :
            Here.Scope.FindLastChar('/', Slash) ? Here.Scope.Left(Slash) : FString();
        Request(TEXT("/api/layout?limit=256&scope=") + Escape(Parent),
            [this, Parent](FJson Doc, FString Error)
            {
                FPage Page;
                if (Doc && Page.Read(Doc, Parent, 0, false, Error))
                {
                    for (FPart& Part : Page.Parts)
                    {
                        if (Part.Kind == TEXT("rack") && Part.Id == Here.Scope)
                        {
                            Scene.Parts.Add(MoveTemp(Part));
                            break;
                        }
                    }
                }
                FinishLayout();
            });
        return;
    }
    FinishLayout();
}

void FSession::FinishLayout()
{
    bLoading = false;
    if (!bError) Status.Reset();
    if (!bError) Scene.BuildInterior(Here.Scope);
    if (Scene.Illustrative() && !Scene.bInventory && Scene.Parts.Num() == 1 && Scene.Parts[0].Id == Here.Scope)
        Select(Here.Scope);
    // Match the desktop's visual profile only for a complete population.
    // A lone tray name is insufficient evidence for a cabinet family.
    for (FPart& Rack : Scene.Parts)
    {
        if (Rack.Kind != TEXT("rack") || Rack.Body != TEXT("rack_cabinet")) continue;
        int32 Compute = 0;
        TMap<FString, int32> Families;
        for (const FPart& Device : Scene.Parts)
        {
            if (Device.Rack != Rack.Id || Device.Role != TEXT("compute")) continue;
            ++Compute;
            const FString Name = Device.Name.ToLower();
            for (const TCHAR* Family : {TEXT("gb200"), TEXT("gb300"), TEXT("vera_rubin")})
            {
                if (Name.StartsWith(FString(Family) + TEXT("_tray_")) ||
                    Name.StartsWith(FString(Family) + TEXT("_compute_")))
                    ++Families.FindOrAdd(Family);
            }
        }
        if (Compute == 18)
            for (const auto& Family : Families)
                if (Family.Value == Compute) Rack.Body = TEXT("rack_") + Family.Key + TEXT("_nvl72");
    }
    for (FPart& Device : Scene.Parts)
    {
        if (Device.Rack.IsEmpty()) continue;
        const FPart* Rack = Find(Device.Rack);
        if (!Rack || !Rack->Body.StartsWith(TEXT("rack_")) || !Rack->Body.EndsWith(TEXT("_nvl72"))) continue;
        const FString Family = Rack->Body.Mid(5).LeftChop(6);
        if (Device.Role == TEXT("compute")) Device.Body = Family + TEXT("_compute_tray");
        if (Device.Role == TEXT("nv_switch") || Device.Role == TEXT("nvswitch"))
            Device.Body = Family + TEXT("_nvlink_tray");
    }
    if (!Here.Isolated.IsEmpty())
    {
        if (const FPart* Part = Find(Here.Isolated))
        {
            Scene = Scene.Isolate(*Part);
            Select(Here.Isolated);
        }
    }
    if (!Scene.Illustrative()) Scene.Parts.Sort([](const FPart& A, const FPart& B)
    {
        if (A.Placed() != B.Placed()) return A.Placed();
        if (A.Kind != B.Kind) return A.Kind == TEXT("rack") || (B.Kind != TEXT("rack") && A.Kind < B.Kind);
        if (A.Rack != B.Rack) return A.Rack < B.Rack;
        if (A.Center.Z != B.Center.Z) return A.Center.Z < B.Center.Z;
        return A.Id < B.Id;
    });
    ++SceneRevision;
    ++InfoRevision;
    UE_LOG(LogTemp, Display, TEXT("CompuTwin loaded scope '%s': %d parts, %d children, %d links, %d levels. %s"),
           *Here.Scope, Scene.Parts.Num(), Scene.Branches.Num(), Scene.Wires.Num(), Scene.Crumbs.Num(), *Status);
}

void FSession::Select(const FString& Id)
{
    ++SelectionVersion;
    ++InfoRevision;
    Selected = Id;
    Detail.Reset();
    Ports.Reset();
    const FPart* Part = Find(Id);
    if (!Part || (Part->Symbol() && !Scene.bInventory) || Part->Kind == TEXT("rack_equipment")) return;
    Detail = TEXT("Reading details…");
    Request(TEXT("/api/detail?kind=") + Part->Kind + TEXT("&address=") + Escape(Id),
        [this, Version = SelectionVersion](FJson Doc, FString Error)
        {
            if (Version != SelectionVersion) return;
            Detail = Error;
            if (Doc)
            {
                if (Text(Doc, TEXT("id")) != Selected) Detail = TEXT("Mismatched detail address");
                else
                {
                    Detail = Text(Doc, TEXT("name"));
                    const FString Tier = Text(Doc, TEXT("tier"));
                    if (!Tier.IsEmpty()) Detail += TEXT("   /   ") + Tier;
                }
            }
            ++InfoRevision;
        });
    if (Part->Kind == TEXT("device")) InspectPorts(*Part);
}

void FSession::InspectPorts(const FPart& Part, const FString& Cursor)
{
    FString Url = TEXT("/api/fabric/base?scope=") + Escape(Part.Owner);
    if (!Cursor.IsEmpty()) Url += TEXT("&cursor=") + Escape(Cursor);
    Request(Url, [this, Version = SelectionVersion, Part, Cursor](FJson Doc, FString Error)
    {
        if (Version != SelectionVersion) return;
        if (Doc && Text(Doc, TEXT("scope")) == Part.Owner)
        {
            for (const auto& V : Items(Object(Doc, TEXT("records")), TEXT("devices")))
            {
                const FJson Row = V->AsObject();
                if (Join(Part.Owner, Text(Row, TEXT("path"))) != Selected) continue;
                for (const auto& Port : Items(Row, TEXT("ports")))
                {
                    const FString Local = Text(Port->AsObject(), TEXT("path"));
                    if (!Local.IsEmpty()) Ports.AddUnique(Join(Part.Owner, Local));
                }
                ++InfoRevision;
                return;
            }
            FString Next = Text(Object(Doc, TEXT("page")), TEXT("next_cursor"));
            if (!Next.IsEmpty() && Next != Cursor) InspectPorts(Part, Next);
        }
        if (!Error.IsEmpty()) Detail = Error;
        ++InfoRevision;
    });
}

void FSession::ClearPath()
{
    ++PathVersion;
    Path = {};
    From.Reset();
    To.Reset();
    PathStatus.Reset();
    ActiveHop = INDEX_NONE;
    ++InfoRevision;
}

void FSession::Trace(const FString& A, const FString& B)
{
    ++PathVersion;
    Path = {};
    From = A;
    To = B;
    ActiveHop = INDEX_NONE;
    ++InfoRevision;
    if (A.IsEmpty() || B.IsEmpty())
    {
        PathStatus = TEXT("Select the other port.");
        return;
    }
    PathStatus = TEXT("Tracing…");
    Request(TEXT("/api/path?from=") + Escape(A) + TEXT("&to=") + Escape(B),
        [this, Version = PathVersion](FJson Doc, FString Error)
        {
            if (Version != PathVersion) return;
            ++InfoRevision;
            if (!Doc || !Path.Read(Doc, From, To))
            {
                PathStatus = Error.IsEmpty() ? TEXT("The backend returned an incomplete path.") : Error;
                return;
            }
            PathStatus = Path.Summary;
            FetchRoutes(0);
        });
}

void FSession::FetchRoutes(int32 Start)
{
    if (Start >= Path.CableIds.Num())
    {
        PathStatus = Path.Summary + FString::Printf(TEXT("\n%d of %d cable routes available"),
                                                   Path.Routes.Num(), Path.CableIds.Num());
        ++InfoRevision;
        return;
    }
    const int32 End = FMath::Min(Start + 512, Path.CableIds.Num());
    FValues Ids;
    for (int32 I = Start; I < End; ++I) Ids.Add(MakeShared<FJsonValueString>(Path.CableIds[I]));
    FJson Body = MakeShared<FJsonObject>();
    Body->SetArrayField(TEXT("cable_ids"), Ids);
    FString Payload;
    FJsonSerializer::Serialize(Body.ToSharedRef(), TJsonWriterFactory<>::Create(&Payload));
    Request(TEXT("/api/packed/cables/positions"),
        [this, Version = PathVersion, End](FJson Doc, FString Error)
        {
            if (Version != PathVersion) return;
            if (!Doc)
            {
                PathStatus = Path.Summary + TEXT("\n") + Error;
                ++InfoRevision;
                return;
            }
            Path.ReadRoutes(Doc);
            FetchRoutes(End);
        }, Payload);
}
}
