#include "ViewerModel.h"

#if WITH_DEV_AUTOMATION_TESTS
#include "ViewerController.h"
#include "ViewerSession.h"
#include "Engine/Engine.h"
#include "Engine/GameViewportClient.h"
#include "Engine/World.h"
#include "Misc/AutomationTest.h"
#include "Serialization/JsonReader.h"
#include "Serialization/JsonSerializer.h"

namespace
{
CT::FJson ParseFixture(const FString& Body)
{
    CT::FJson Document;
    const auto Reader = TJsonReaderFactory<>::Create(Body);
    FJsonSerializer::Deserialize(Reader, Document);
    return Document;
}
}

IMPLEMENT_SIMPLE_AUTOMATION_TEST(FViewerScopeTest, "CompuTwin.Viewer.ScopedLayout",
    EAutomationTestFlags::ClientContext | EAutomationTestFlags::EngineFilter)

bool FViewerScopeTest::RunTest(const FString&)
{
    const auto Data = ParseFixture(TEXT(R"({
      "format":"computwin.viewer-layout.v1", "scope":"floor", "units":"m",
      "frame":{"offset_m":[10,0,5],"rotation_udeg":90000000},
      "page":{"next_cursor":"opaque+a/1="},
      "records":{"racks":[],"devices":[],"panels":[],"rack_equipment":[],
                 "unplaced_devices":[{"path":"spine","node_kind":"switch"}]},
      "runs":[
        {"address":"floor/c[{}]","term":"c","first":0,"count":4000,"kind":"cable","below":"0",
         "frame":{"offset_m":[0,0,0],"step_m":[0,0,0],"rotation_udeg":0}},
        {"address":"floor/racks[{}]","term":"r","first":7,"count":1000000,"kind":"rack",
         "frame":{"offset_m":[2,0,0],"step_m":[1,0,0],"rotation_udeg":-90000000},
         "diagram_frame":{"offset_m":[1,0,0],"step_m":[0,0,2]}}],
      "terms":{
        "c":{"records":{"racks":[],"panels":[],"devices":[],"rack_equipment":[],"unplaced_devices":[]}},
        "r":{"records":{"racks":[{"id":"","width":0.6,"height":2,"depth":1,
             "x":0,"y":0,"z":0,"position_kind":"diagram"}],
             "devices":[],"panels":[],"rack_equipment":[],"unplaced_devices":[]}}}
    })"));
    CT::FPage Page;
    FString Error;
    if (!TestTrue(TEXT("Read placement page"), Page.Read(Data, TEXT("floor"), 96, true, Error)))
        return false;
    TestEqual(TEXT("Opaque cursor preserved"), Page.Next, FString(TEXT("opaque+a/1=")));
    TestEqual(TEXT("Windows do not expand a million placements"), Page.Parts.Num(), CT::Window + 1);
    if (Page.Parts.Num() < 2) return false;
    TestFalse(TEXT("Unplaced is inventory only"), Page.Parts[0].Placed());
    TestEqual(TEXT("Absolute address"), Page.Parts[1].Id, FString(TEXT("floor/racks[103]")));
    // Source X is rotated into -Z, followed by the world-space diagram shift.
    TestTrue(TEXT("World transform"), Page.Parts[1].Center.Equals(FVector(-9900, 1100, 100), .001));
    TestTrue(TEXT("Opposite rotations cancel"), Page.Parts[1].Rotation.Equals(FQuat::Identity, .0001));
    CT::FSession Session(TEXT(""));
    Session.Here.Scope = TEXT("floor");
    Session.Scene = Page;
    Session.Scene.Branches.Add({TEXT("floor/row"), TEXT("row"), TEXT("552")});
    TestTrue(TEXT("Enter a row with no separate body"), Session.CanEnter(TEXT("floor/row")));
    TestFalse(TEXT("No arbitrary paths"), Session.CanEnter(TEXT("floor/unknown")));
    CT::FPage Inventory;
    Inventory.Parts.Add(Page.Parts[0]);
    Inventory.BuildInterior(TEXT("floor"));
    TestTrue(TEXT("Inventory alone must render a labeled diagram"), Inventory.Illustrative());
    if (TestEqual(TEXT("Retain the inventory item"), Inventory.Parts.Num(), 1))
    {
        TestTrue(TEXT("Unplaced device has a pickable symbol"), Inventory.Parts[0].Symbol()
            && Inventory.Parts[0].Placed());
        TestEqual(TEXT("Retain the device identity"), Inventory.Parts[0].Id, FString(TEXT("floor/spine")));
    }
    TestFalse(TEXT("Reject wrong scope"), Page.Read(Data, TEXT("other"), 0, true, Error));
    Data->SetStringField(TEXT("units"), TEXT("mm"));
    TestFalse(TEXT("Reject wrong units"), Page.Read(Data, TEXT("floor"), 0, true, Error));
    return true;
}

IMPLEMENT_SIMPLE_AUTOMATION_TEST(FViewerPickTest, "CompuTwin.Viewer.PickingAndGeometry",
    EAutomationTestFlags::ClientContext | EAutomationTestFlags::EngineFilter)

bool FViewerPickTest::RunTest(const FString&)
{
    CT::FPart Rack;
    Rack.Id = TEXT("r");
    Rack.Kind = TEXT("rack");
    Rack.Size = FVector(100, 60, 200);
    Rack.Center = FVector(20, 10, 100);
    Rack.Rotation = FRotator(0, 90, 0).Quaternion();
    const FBox Authored(FVector(-30, -55, 0), FVector(30, 55, 210));
    const FBox Imported = Authored.TransformBy(Rack.BodyTransform(Authored, true));
    TestTrue(TEXT("Imported pivot"), Imported.GetCenter().Equals(Rack.Center, .001));
    TestTrue(TEXT("Centimetre dimensions"), Imported.GetSize().Equals(FVector(60, 100, 200), .001));
    auto CheckOpening = [&](const TCHAR* Body, double Top, double Base, double Crown)
    {
        CT::FPart Shell = Rack;
        Shell.Body = Body;
        const FBox Mesh(FVector(-30, -55, 0), FVector(30, 55, Top));
        const FTransform Fit = Shell.BodyTransform(Mesh, true);
        TestTrue(TEXT("Base clears the first U"), Fit.TransformPosition(FVector(0, 0, Base)).Z <= .01);
        TestTrue(TEXT("Crown clears the last U"), Fit.TransformPosition(FVector(0, 0, Crown)).Z >= 199.99);
    };
    CheckOpening(TEXT("rack_cabinet"), 210, 9, 203);
    CheckOpening(TEXT("rack_gb200_nvl72"), 223.6, 6, 219.2);
    CT::FPart Device;
    Device.Id = TEXT("r/host");
    Device.Rack = Rack.Id;
    Device.Kind = TEXT("device");
    Device.Size = FVector(75, 48.26, 8.8);
    Device.Rotation = Rack.Rotation;
    Device.Center = Rack.Center;
    const FVector Eye(20,-250,100), Ray(0,1,0);
    TestEqual(TEXT("Select contained device"), CT::Pick({Rack, Device}, Eye, Ray), Device.Id);
    TestEqual(TEXT("Select exposed rack"), CT::Pick({Rack, Device}, Eye + FVector(0,0,30), Ray), Rack.Id);
    TestTrue(TEXT("Ray misses"), CT::Pick({Rack, Device}, Eye, -Ray).IsEmpty());
    TestTrue(TEXT("Distant cabinet has a marker"), Rack.NeedsMarker(Rack.Size.GetMax() * 180, {}));
    TestFalse(TEXT("Marker goes away on approach"), Rack.NeedsMarker(Rack.Size.GetMax() * 4, {}));
    TestTrue(TEXT("Distant device on another record page"), Device.NeedsMarker(36000, {}));
    TestFalse(TEXT("Share the visible cabinet marker"), Device.NeedsMarker(36000, {Rack.Id}));
    return true;
}

IMPLEMENT_SIMPLE_AUTOMATION_TEST(FViewerPathTest, "CompuTwin.Viewer.PathAndBoundary",
    EAutomationTestFlags::ClientContext | EAutomationTestFlags::EngineFilter)

bool FViewerPathTest::RunTest(const FString&)
{
    TestTrue(TEXT("Local"), CT::IsLocalApi(TEXT("http://127.0.0.1:49152")));
    for (const TCHAR* Bad : {TEXT("https://127.0.0.1:80"), TEXT("http://127.0.0.1:0"),
        TEXT("http://127.0.0.1:65536"), TEXT("http://example.org:80"), TEXT("http://127.0.0.1:1/a")})
        TestFalse(TEXT("Reject invalid API"), CT::IsLocalApi(Bad));
    const auto Doc = ParseFixture(TEXT(R"({"from":{"path":"a"},"to":{"path":"b"},
        "hops":[{"from_path":"a","to_path":"b","relation":"physical-cable","cable_ids":["link"]}]})"));
    CT::FTrace Trace;
    TestTrue(TEXT("Backend path accepted"), Trace.Read(Doc, TEXT("a"), TEXT("b")));
    TestFalse(TEXT("Reject wrong port"), Trace.Read(Doc, TEXT("x"), TEXT("b")));
    Trace.ReadRoutes(ParseFixture(TEXT(R"({"cables":[{"cable_id":"link","ax":0,"ay":0,"az":0,
       "bx":2,"by":1,"bz":3,"routing":{"kind":"layout_guidance","points":[[0,0,0],[0,1,3]]}}]})")));
    TestTrue(TEXT("No invented geometry for mismatched endpoint"), Trace.Routes.IsEmpty());
    Trace.ReadRoutes(ParseFixture(TEXT(R"({"cables":[{"cable_id":"link","ax":0,"ay":0,"az":0,
       "bx":2,"by":1,"bz":3,"routing":{"kind":"assigned_pathway","points":[[0,0,0],[2,1,3]]}}]})")));
    if (!TestTrue(TEXT("Accept complete route"), Trace.Routes.Contains(TEXT("link")))) return false;
    TestTrue(TEXT("Convert route axes"), Trace.Routes[TEXT("link")].Last().Equals(FVector(-300,200,100)));
    return true;
}

IMPLEMENT_SIMPLE_AUTOMATION_TEST(FViewerInteriorTest, "CompuTwin.Viewer.Interior",
    EAutomationTestFlags::ClientContext | EAutomationTestFlags::EngineFilter)

bool FViewerInteriorTest::RunTest(const FString&)
{
    const auto Data = ParseFixture(TEXT(R"({
        "owner":"host",
        "components":[{"id":"socket/cpu","kind":"cpu_package"},
            {"id":"socket/cpu/die","parent":"socket/cpu","kind":"die"},
            {"id":"socket/channel","kind":"internal_link"},
            {"id":"socket/ram","kind":"memory_module"}],
        "links":[
            {"from":{"component":"socket/channel","port":"a"},
             "to":{"component":"socket/cpu/die","port":"mem"},"medium":"ddr"},
            {"from":{"component":"socket/channel","port":"b"},
             "to":{"component":"socket/ram","port":"in"},"medium":"ddr"}]
    })"));
    CT::FPage Page;
    Page.Interior = Data;
    Page.Branches = {{TEXT("host/socket/cpu"), TEXT("cpu_package"), TEXT("1")},
                     {TEXT("host/socket/ram"), TEXT("memory_module"), TEXT("0")}};
    Page.BuildInterior(TEXT("host/socket"));
    if (!TestEqual(TEXT("One internal channel"), Page.Wires.Num(), 1)) return false;
    TestEqual(TEXT("Endpoint projected to visible package"), Page.Wires[0].A, Page.Branches[0].Id);
    TestEqual(TEXT("Exact RAM identity"), Page.Wires[0].B, Page.Branches[1].Id);
    TestTrue(TEXT("Generated positions stay symbolic"), Page.Parts[0].Symbol());
    TestFalse(TEXT("Symbol boxes do not overlap"), Page.Parts[0].Bounds().Intersect(Page.Parts[1].Bounds()));
    CT::FPage Foreign;
    Foreign.Branches = Page.Branches;
    Foreign.Interior = Data;
    Data->SetStringField(TEXT("owner"), TEXT("other"));
    Foreign.BuildInterior(TEXT("host/socket"));
    TestTrue(TEXT("No foreign connections"), Foreign.Wires.IsEmpty());
    TestFalse(TEXT("No foreign facts"), Foreign.Parts[0].Facts.IsValid());
    CT::FPage Leaf;
    Leaf.Crumbs.Add({TEXT("die/cores[6]/core"), TEXT("core"), {}});
    Leaf.BuildInterior(Leaf.Crumbs[0].Id);
    TestEqual(TEXT("A leaf remains inspectable"), Leaf.Parts[0].Caption, FString(TEXT("Core 6")));
    CT::FPage Mesh;
    const FString Parent = TEXT("chips[2]/chip/mesh");
    Mesh.Branches = {{Parent + TEXT("/rows[0]/columns[3]/entry/core"), TEXT("core"), {}},
                     {Parent + TEXT("/rows[1]/columns[3]/entry/core"), TEXT("core"), {}},
                     {Parent + TEXT("/rows[1]/columns[3]/bank"), TEXT("memory_chip"), {}}};
    Mesh.BuildInterior(Parent);
    TestEqual(TEXT("Local indices through wrapper"), Mesh.Parts[0].Caption, FString(TEXT("Core 0,3")));
    TestEqual(TEXT("Same column on another row"), Mesh.Parts[1].Caption, FString(TEXT("Core 1,3")));
    TestEqual(TEXT("Bank at same coordinates"), Mesh.Parts[2].Caption, FString(TEXT("DRAM 1,3")));
    CT::FPage Stack;
    for (int32 I = 0; I < 384; ++I)
    {
        auto& P = Stack.Parts.AddDefaulted_GetRef();
        P.Id = FString::Printf(TEXT("rack/node%d"), I);
        P.Rack = TEXT("rack");
        P.Kind = TEXT("device");
        P.PositionKind = TEXT("diagram");
        P.Center = FVector(0, 0, I * 22 + 11);
        P.Size = FVector(75, 48, 22);
    }
    auto& Rack = Stack.Parts.AddDefaulted_GetRef();
    Rack.Id = Rack.Kind = TEXT("rack");
    Rack.Size = FVector(100, 60, 8454);
    Rack.Center = FVector(0, 0, Rack.Size.Z / 2);
    CT::FPage Physical = Stack;
    Physical.Parts[0].PositionKind = TEXT("materialized");
    Physical.BuildInterior(TEXT("rack"));
    TestEqual(TEXT("Preserve physical placement"), Physical.Parts.Last().Size.Z, 8454.);
    Stack.BuildInterior(TEXT("rack"));
    TestTrue(TEXT("Fold a tall diagram into legible columns"), Stack.Parts.Last().Size.Z < 8 * Stack.Parts.Last().Size.Y);
    TestTrue(TEXT("Preserve every node in its cabinet"), Stack.Parts.Num() == 385 &&
        !Stack.Parts.ContainsByPredicate([&](const CT::FPart& P) {
            return !Stack.Parts.Last().Bounds().ExpandBy(.01).IsInside(P.Bounds());
        }));
    TestTrue(TEXT("Keep distinct elevations and columns"),
        FMath::Abs(Stack.Parts[0].Center.Y - Stack.Parts[383].Center.Y) >= 48);
    return true;
}

// Exercise the same projected hit points and navigation actions as the
// viewport. Run only against the live rack-to-chip fixture with rendering.
class FRackWalk final : public IAutomationLatentCommand
{
public:
    explicit FRackWalk(FAutomationTestBase* Test) : Test(Test) {}
    bool Update() override
    {
        if (FPlatformTime::Seconds() - Start > 30)
        {
            Test->AddError(TEXT("Timed out waiting for rack navigation"));
            return true;
        }
        UGameViewportClient* View = GEngine->GameViewport;
        if (!View || !View->GetWorld()) return false;
        auto* Controller = Cast<AViewerController>(View->GetWorld()->GetFirstPlayerController());
        if (!Controller || !Controller->Session() || !Controller->Session()->Idle()) return false;
        auto& Session = *Controller->Session();
        if (++Frames < 6) return false;
        Frames = 0;
        const FString Host = TEXT("rack/servers[4]/host");
        const FString Socket = Host + TEXT("/hardware/sockets[0]/socket");
        const FString Die = Socket + TEXT("/cpu/die");
        const TArray<FString> Route = {TEXT(""), TEXT("rack"), Host, Host + TEXT("/hardware"),
            Socket, Socket + TEXT("/cpu"), Die, Die + TEXT("/cores[3]/core")};
        if (!Test->TestEqual(TEXT("Reached expected placement"), Session.Here.Scope, Route[Step])) return true;
        if (Step == 4) Test->TestEqual(TEXT("Eight socket links"), Session.Scene.Wires.Num(), 8);
        if (Step == 6) Test->TestEqual(TEXT("Eight cores"), Session.Scene.Parts.Num(), 8);
        if (Step == 7)
        {
            Test->TestFalse(TEXT("No descent past a leaf"), Session.CanEnter(Session.Here.Scope));
            Session.Back();
            --Step;
            bReturning = true;
            return false;
        }
        if (bReturning)
        {
            if (Step == 4) return true;
            if (!Test->TestTrue(TEXT("Breadcrumbs available"), Session.Scene.Crumbs.IsValidIndex(3))) return true;
            Session.Open({Session.Scene.Crumbs[3].Id, 0, {}});
            Step = 4;
            return false;
        }
        const auto* Part = Session.Find(Route[++Step]);
        if (!Test->TestNotNull(TEXT("Placement in scene"), Part)) return true;
        if (Step == 1) Session.Enter(Part->Id);
        else
        {
            FVector2D Pixel;
            // Use the front face of the stacked server. The other symbols are
            // picked on their top face, just like the projected Slate labels.
            FVector Anchor = Part->Center;
            if (Part->Symbol()) Anchor.Z += Part->Size.Z * .499;
            else Anchor.X -= Part->Size.X * .499;
            if (!Test->TestTrue(TEXT("Projected target"), Controller->ProjectWorldLocationToScreen(Anchor, Pixel)))
                return true;
            Controller->PickAt(Pixel, true);
        }
        return false;
    }
private:
    FAutomationTestBase* Test;
    const double Start = FPlatformTime::Seconds();
    int32 Frames = 0, Step = 0;
    bool bReturning = false;
};

IMPLEMENT_SIMPLE_AUTOMATION_TEST(FViewerRackWalk, "CompuTwin.Live.RackWalk",
    EAutomationTestFlags::ClientContext | EAutomationTestFlags::EngineFilter)

bool FViewerRackWalk::RunTest(const FString&)
{
    ADD_LATENT_AUTOMATION_COMMAND(FRackWalk(this));
    return true;
}

// Walk the generated row, tray and chip scopes. Pick the last core on
// the third window, then make sure Back restores that exact window.
class FMeshWalk final : public IAutomationLatentCommand
{
public:
    explicit FMeshWalk(FAutomationTestBase* InTest) : Test(InTest)
    {
        Route.Add(TEXT(""));
        for (const TCHAR* Name : {TEXT("DC"), TEXT("hall"), TEXT("rows[0]/row"),
             TEXT("racks[0]/p22/rack"), TEXT("trays[0]/tray"), TEXT("boards[0]/computer"),
             TEXT("board"), TEXT("chips[0]/chip"), TEXT("mesh")})
            Route.Add(CT::Join(Route.Last(), Name));
    }

    bool Update() override
    {
        if (FPlatformTime::Seconds() - Start > 40)
        {
            Test->AddError(TEXT("Timed out walking the RISC-V hall"));
            return true;
        }
        UGameViewportClient* View = GEngine->GameViewport;
        if (!View || !View->GetWorld()) return false;
        auto* Controller = Cast<AViewerController>(View->GetWorld()->GetFirstPlayerController());
        if (!Controller || !Controller->Session() || !Controller->Session()->Idle()) return false;
        auto& Session = *Controller->Session();
        if (++Frames < 6) return false;
        Frames = 0;
        if (!Test->TestTrue(*Session.Status, Session.Status.IsEmpty())) return true;
        if (Step < 0)
        {
            Session.Open({}, false);
            ++Step;
            return false;
        }
        if (Step < Route.Num() - 1)
        {
            if (!Test->TestEqual(TEXT("Placement on route"), Session.Here.Scope, Route[Step])) return true;
            if (Session.Scene.bIsolated)
            {
                Test->TestEqual(TEXT("One isolated computer"), Session.Scene.Parts.Num(), 1);
                Test->TestNotNull(TEXT("Isolated model address"), Session.Find(Route[6]));
                Test->TestEqual(TEXT("Selected computer"), Session.Selected, Route[6]);
                Test->TestEqual(TEXT("Computer ports from inside the rack"), Session.Ports.Num(), 1);
                bInspected = true;
                Session.Back();
                return false;
            }
            if (Step >= 2 && Step <= 4)
            {
                int32 Racks = 0, Computers = 0, Switches = 0;
                for (const auto& P : Session.Scene.Parts)
                {
                    if (!P.Placed() || P.Symbol()) continue;
                    if (P.Kind == TEXT("rack")) ++Racks;
                    if (P.Role == TEXT("compute")) ++Computers;
                    if (P.Role == TEXT("switch")) ++Switches;
                }
                Test->TestEqual(TEXT("Physical cabinets"), Racks, Step == 2 ? 42 : Step == 3 ? 10 : 1);
                Test->TestEqual(TEXT("Nested computers"), Computers, Step == 2 ? 128 : Step == 3 ? 32 : 4);
                Test->TestEqual(TEXT("Network switches"), Switches, Step == 2 ? 10 : Step == 3 ? 2 : 0);
                const FString RackId = Step == 2 ? TEXT("DC/hall/rows[3]/row/racks[7]/p22/rack") : Route[4];
                const auto* Rack = Session.Find(RackId);
                if (!Test->TestNotNull(TEXT("Rack in scene"), Rack)) return true;
                double Top = Rack->Bounds().Min.Z;
                for (int32 I = 0; I < 4; ++I)
                {
                    const FString Id = RackId + FString::Printf(TEXT("/trays[%d]/tray/boards[%d]/computer"), I/2, I%2);
                    const auto* Device = Session.Find(Id);
                    if (!Test->TestNotNull(TEXT("Addressable computer inside tray"), Device)) return true;
                    Test->TestEqual(TEXT("Cabinet owner"), Device->Rack, RackId);
                    const FBox Bounds = Device->Bounds();
                    Test->TestTrue(TEXT("Computer within cabinet"), Rack->Bounds().ExpandBy(.01).IsInside(Bounds));
                    Test->TestTrue(TEXT("Separate elevations"), Bounds.Min.Z >= Top - .01);
                    Top = Bounds.Max.Z;
                }
                if (Step == 4 && !bInspected)
                {
                    Session.Select(Route[6]);
                    Session.Isolate(Route[6]);
                    if (!Test->TestTrue(TEXT("Entered isolation"), Session.Scene.bIsolated)) return true;
                    return false;
                }
            }
            const FString& Child = Route[++Step];
            if (!Test->TestTrue(*Child, Session.CanEnter(Child))) return true;
            Session.Enter(Child);
            return false;
        }
        const FString& Mesh = Route.Last();
        const FString Core = Mesh + TEXT("/rows[7]/columns[15]/ordinary/core");
        if (bPicked && !bBack)
        {
            if (!Test->TestEqual(TEXT("Last core"), Session.Here.Scope, Core)) return true;
            if (!Test->TestEqual(TEXT("Complete hierarchy"), Session.Scene.Crumbs.Num(), 10)) return true;
            Test->TestEqual(TEXT("Last breadcrumb"), Session.Scene.CrumbCaption(9), FString(TEXT("Core 7,15")));
            Session.Back();
            bBack = true;
            return false;
        }
        if (!Test->TestEqual(TEXT("Mesh scope"), Session.Here.Scope, Mesh)) return true;
        if (!Test->TestEqual(TEXT("Mesh children"), Session.Scene.Children, int64(256))) return true;
        if (bBack)
        {
            Test->TestEqual(TEXT("Restored last window"), Session.Here.Offset, int64(192));
            Test->TestNotNull(TEXT("Core still available"), Session.Find(Core));
            return true;
        }
        if (Session.Here.Offset + CT::Window < Session.Scene.Children)
        {
            Session.Open({Mesh, Session.Here.Offset + CT::Window, {}});
            return false;
        }
        const auto* Part = Session.Find(Core);
        if (!Test->TestNotNull(TEXT("Last core in scene"), Part)) return true;
        FVector2D Pixel;
        const FVector Top = Part->Center + FVector(0, 0, Part->Size.Z * .499);
        if (!Test->TestTrue(TEXT("Core projected"), Controller->ProjectWorldLocationToScreen(Top, Pixel))) return true;
        Controller->PickAt(Pixel, true);
        bPicked = true;
        return false;
    }
private:
    FAutomationTestBase* Test;
    TArray<FString> Route;
    const double Start = FPlatformTime::Seconds();
    int32 Frames = 0, Step = -1;
    bool bPicked = false, bBack = false, bInspected = false;
};

IMPLEMENT_SIMPLE_AUTOMATION_TEST(FViewerMeshWalk, "CompuTwin.Live.MeshWalk",
    EAutomationTestFlags::ClientContext | EAutomationTestFlags::EngineFilter)

bool FViewerMeshWalk::RunTest(const FString&)
{
    ADD_LATENT_AUTOMATION_COMMAND(FMeshWalk(this));
    return true;
}
#endif
