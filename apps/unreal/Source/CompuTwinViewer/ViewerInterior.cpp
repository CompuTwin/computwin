#include "ViewerModel.h"

namespace CT
{
FString FBranch::Caption(const FString& Parent) const
{
    // A single placement can include multiple generate blocks and wrappers.
    // Only the exact parent boundary distinguishes its indices from ancestors'.
    const FString Local = Parent.IsEmpty() ? Id : Id.Mid(Parent.Len() + 1);
    FString Tail;
    if (!Local.Split(TEXT("/"), nullptr, &Tail, ESearchCase::CaseSensitive, ESearchDir::FromEnd))
        Tail = Local;
    FString Index;
    for (int32 At = 0; At < Local.Len(); ++At)
    {
        if (Local[At] != '[') continue;
        const int32 End = Local.Find(TEXT("]"), ESearchCase::CaseSensitive, ESearchDir::FromStart, At + 1);
        if (End == INDEX_NONE) break;
        Index += Index.IsEmpty() ? TEXT(" ") : TEXT(",");
        Index += Local.Mid(At + 1, End - At - 1);
        At = End;
    }
    int32 Bracket;
    if (Tail.EndsWith(TEXT("]")) && Tail.FindChar('[', Bracket)) Tail.LeftInline(Bracket);
    if (Kind == TEXT("cpu_package")) return TEXT("CPU package") + Index;
    if (Kind == TEXT("gpu_package")) return TEXT("GPU package") + Index;
    if (Kind == TEXT("pcie_switch")) return TEXT("PCIe switch") + Index;
    if (Kind == TEXT("memory_module")) return TEXT("DIMM") + Index;
    if (Kind == TEXT("memory_chip")) return TEXT("DRAM") + Index;
    if (Kind == TEXT("nic_controller")) return TEXT("NIC") + Index;
    if (Kind == TEXT("network_asic")) return TEXT("Switch ASIC") + Index;
    if (Kind == TEXT("connector_cage")) return TEXT("Connector cage") + Index;
    if (Kind == TEXT("socket")) return TEXT("Socket") + Index;
    if (Kind == TEXT("core")) return TEXT("Core") + Index;
    if (Kind == TEXT("die")) return TEXT("Die") + Index;
    if (Tail == TEXT("nvme")) return TEXT("NVMe") + Index;
    if (Tail == TEXT("host") || Tail == TEXT("node")) return TEXT("Server") + Index;
    if (Tail == TEXT("hardware")) return TEXT("Hardware") + Index;
    if (Tail == TEXT("psu") || Tail == TEXT("ups") || Tail == TEXT("pdu")) return Tail.ToUpper() + Index;
    Tail.ReplaceInline(TEXT("_"), TEXT(" "));
    return Tail.Left(1).ToUpper() + Tail.Mid(1) + Index;
}

namespace
{
// All dimensions in this file are display units for a symbolic view. They
// never feed the model or the physical dimensions shown in the Inspector.
void Position(FPart& P, double X, double Y, double Depth, double Width, double Height)
{
    P.Center = FVector(X, Y, Height / 2);
    P.Size = FVector(Depth, Width, Height);
}

void Arrange(FPage& Page)
{
    TArray<FPart>& Parts = Page.Parts;
    const int32 N = Parts.Num();
    const auto Count = [&](const TCHAR* Role) {
        int32 Num = 0;
        for (const auto& P : Parts) Num += P.Role == Role;
        return Num;
    };
    // Use authored board origins and angles together. Mixing unspecified
    // coordinates into that frame would give them false physical meaning.
    const bool bOrigins = N > 1 && !Parts.ContainsByPredicate([](const FPart& P) {
        return !Object(P.Facts, TEXT("placement"));
    });
    if (bOrigins)
    {
        TArray<FVector2D> Origins;
        FBox2D Area(ForceInit);
        double Pitch = DBL_MAX;
        for (const FPart& P : Parts)
        {
            const FJson Pose = Object(P.Facts, TEXT("placement"));
            FVector2D Point(Number(Pose, TEXT("y_nm")), Number(Pose, TEXT("x_nm")));
            for (auto Other : Origins) Pitch = FMath::Min(Pitch, FVector2D::Distance(Point, Other));
            Area += Point;
            Origins.Add(Point);
        }
        if (Pitch > 0 && Area.GetSize().GetMax() > 0)
        {
            const double Scale = 150 / Area.GetSize().GetMax();
            const double Size = FMath::Min(30., Pitch * Scale * .61);
            Page.BoardSize = Area.GetSize() * Scale + FVector2D(44, 44);
            for (int32 I = 0; I < N; ++I)
            {
                const auto XY = (Origins[I] - Area.GetCenter()) * Scale;
                Position(Parts[I], XY.X, XY.Y, Size, Size, Size * .18);
                Parts[I].Rotation = FRotator(0, -Number(Object(Parts[I].Facts, TEXT("placement")),
                    TEXT("rotation_udeg")) / 1.e6, 0).Quaternion();
            }
            return;
        }
    }

    const int32 Memory = Count(TEXT("memory_module"));
    const int32 Others = N - Memory - 1;
    if (Count(TEXT("cpu_package")) == 1 && Memory > 0 && Memory <= 8 && Others > 0 && Others <= 6)
    {
        Page.BoardSize = FVector2D(128, 192);
        int32 Dimm = 0, Device = 0;
        for (FPart& P : Parts)
        {
            if (P.Role == TEXT("cpu_package")) Position(P, 22, 0, 52, 54, 9);
            else if (P.Role == TEXT("memory_module"))
            {
                const double Side = Dimm % 2 ? 1 : -1;
                const double Separation = 41 + (Dimm / 2) * (42. / FMath::Max(1, (Memory - 1) / 2));
                Position(P, 22, Side * Separation, 58, 10, 11);
                ++Dimm;
            }
            else
            {
                const double Gap = 170. / Others;
                Position(P, -33, Gap * (Device++ - (Others - 1) / 2.), 28, FMath::Min(34., Gap * .78), 6);
            }
        }
        return;
    }

    const bool bCores = Count(TEXT("core")) == N;
    const bool bDram = Count(TEXT("memory_chip")) == N;
    const bool bSockets = Count(TEXT("socket")) == N;
    const int32 Columns = FMath::Min(N, FMath::CeilToInt(FMath::Sqrt(N * (bDram ? 3.f : 1.42f))));
    const int32 Rows = FMath::DivideAndRoundUp(N, Columns);
    const double Gap = bCores ? 5 : bDram ? 6 : 13;
    const double Width = N == 1 ? 100 : bCores ? 38 : bDram ? 20 : 47;
    const double Depth = Width * (bDram ? 1.26 : bSockets ? 1 : N == 1 ? .80 : .86);
    Page.BoardSize = FVector2D(Rows * (Depth + Gap) + 16, Columns * (Width + Gap) + 16);
    for (int32 I = 0; I < N; ++I)
    {
        int32 Row = I / Columns, Column = I % Columns;
        const int32 InRow = FMath::Min(Columns, N - Row * Columns);
        Position(Parts[I], ((Rows - 1) * .5 - Row) * (Depth + Gap),
                 (Column - (InRow - 1) * .5) * (Width + Gap),
                 Depth, Width, Width * (bCores ? .105 : .16));
    }
}

void Connect(FPage& Page, const FString& Owner, const TMap<FString, FJson>& Facts)
{
    // A die terminal may be inside a visible CPU package. Follow modeled
    // containment to its visible representative, preserving the exact terminal.
    TMap<FString, FPart*> Visible;
    for (FPart& P : Page.Parts) Visible.Add(P.Id, &P);
    auto Representative = [&](FString Id) -> FPart*
    {
        for (int32 I = 0; I <= Facts.Num() && !Id.IsEmpty(); ++I)
        {
            if (auto** Part = Visible.Find(Join(Owner, Id))) return *Part;
            Id = Text(Facts.FindRef(Id), TEXT("parent"));
        }
        return nullptr;
    };
    struct FEnd { FPart* Part; FString Path, Medium; };
    TMap<FString, TArray<FEnd>> Nets;
    auto Add = [&](const FEnd& A, const FEnd& B, const FString& Id)
    {
        if (A.Part == B.Part) return;
        if (A.Part) A.Part->Connections.AddUnique(A.Medium + TEXT("   ·   ") + B.Path);
        if (B.Part) B.Part->Connections.AddUnique(B.Medium + TEXT("   ·   ") + A.Path);
        if (A.Part && B.Part)
            Page.Wires.Add({A.Part->Id, B.Part->Id, A.Medium, Join(Owner, Id)});
    };
    for (const auto& Value : Items(Page.Interior, TEXT("links")))
    {
        const FJson Link = Value->AsObject();
        const FString Medium = Text(Link, TEXT("medium"));
        const FJson A = Object(Link, TEXT("from")), B = Object(Link, TEXT("to"));
        const FString From = Text(A, TEXT("component")), To = Text(B, TEXT("component"));
        if (From.IsEmpty() || To.IsEmpty() || Medium.IsEmpty()) continue;
        const FEnd First{Representative(From), Join(From, Text(A, TEXT("port"))), Medium};
        const FEnd Last{Representative(To), Join(To, Text(B, TEXT("port"))), Medium};
        const auto Conductor = [&](const FString& Id) {
            const FString Kind = Text(Facts.FindRef(Id), TEXT("kind"));
            return Kind == TEXT("internal_link") || Kind == TEXT("shared_bus");
        };
        if (Conductor(From)) Nets.FindOrAdd(From).Add(Last);
        else if (Conductor(To)) Nets.FindOrAdd(To).Add(First);
        else Add(First, Last, Text(Link, TEXT("id")));
    }
    for (const auto& Net : Nets)
    {
        // A multi-drop bus is one shared connection, never a set of invented pairs.
        if (Net.Value.Num() == 2) Add(Net.Value[0], Net.Value[1], Net.Key);
        else for (const FEnd& End : Net.Value)
            if (End.Part) End.Part->Connections.AddUnique(End.Medium + TEXT("   ·   ") + Net.Key);
    }
}
}

// Generated elevations can stack hundreds of devices, or leave a large
// gap between two groups in a child scope. Fold only a single diagram stack.
// Authored device positions and scenes with multiple cabinets stay intact.
static void FoldDiagram(FPage& Page)
{
    TArray<FPart*> Devices;
    FPart* Cabinet = nullptr;
    FBox Bounds(ForceInit);
    FVector Cell = FVector::ZeroVector;
    for (FPart& P : Page.Parts)
    {
        if (!P.Placed()) continue;
        Bounds += P.Bounds();
        if (P.Kind == TEXT("rack"))
        {
            if (Cabinet) return;
            Cabinet = &P;
            continue;
        }
        if (P.PositionKind != TEXT("diagram")) return;
        Cell = Cell.ComponentMax(P.Size);
        Devices.Add(&P);
    }
    if (Devices.Num() < 2) return;
    const FVector Span = Bounds.GetSize();
    if (Span.Z <= 8 * FMath::Max(Span.X, Span.Y)) return;

    Devices.StableSort([](const FPart& A, const FPart& B) { return A.Center.Z < B.Center.Z; });
    Cell *= FVector(1.1, 1.08, 1.02);
    const int32 Columns = FMath::Clamp(FMath::CeilToInt(
        FMath::Sqrt(Devices.Num() * Cell.Z / Cell.Y)), 1, Devices.Num());
    const int32 Rows = FMath::DivideAndRoundUp(Devices.Num(), Columns);
    for (int32 I = 0; I < Devices.Num(); ++I)
    {
        FPart& P = *Devices[I];
        P.Rotation = FQuat::Identity;
        P.Center = FVector(0, (I / Rows - .5 * (Columns - 1)) * Cell.Y, (I % Rows + .5) * Cell.Z);
    }
    if (Cabinet)
    {
        // These are the envelope of the drawing, never hardware dimensions.
        Cabinet->Rotation = FQuat::Identity;
        Cabinet->Size = FVector(Cell.X, Columns * Cell.Y, Rows * Cell.Z) * 1.08;
        Cabinet->Center = FVector(0, 0, Rows * Cell.Z * .5);
    }
    Page.bFoldedDiagram = true;
}

FPage FPage::Isolate(const FPart& Part) const
{
    FPage View;
    View.bIsolated = true;
    View.bFoldedDiagram = bFoldedDiagram && Part.Kind == TEXT("rack");
    View.Crumbs = Crumbs;
    View.Interior = Interior;
    View.bFacility = bFacility;
    View.Branches = Branches.FilterByPredicate([&](const FBranch& B) { return B.Id == Part.Id; });
    FPart& P = View.Parts.Add_GetRef(Part);
    // Reset only the display transform. The identity and hardware dimensions
    // come from the selected part and Back restores the enclosing placement.
    P.Rotation = FQuat::Identity;
    P.Center = FVector(0, 0, P.Size.Z / 2);
    if (!P.Placed() || P.Symbol())
    {
        View.bInventory = P.Kind == TEXT("device");
        P.PositionKind = TEXT("illustrative");
        if (P.Caption.IsEmpty()) P.Caption = FBranch{P.Id, P.Role, {}}.Caption({});
        Arrange(View);
    }
    return View;
}

void FPage::BuildInterior(const FString& Scope)
{
    // Preserve placed rack and equipment scenes.
    // Only an enclosing device's own shell gives way to its internals.
    const bool bShell = Parts.Num() == 1 && Parts[0].Id == Scope && Parts[0].Kind == TEXT("device");
    if (!Parts.IsEmpty() && (!bShell || Branches.IsEmpty()) &&
        !Parts.ContainsByPredicate([](const FPart& P) { return P.Placed(); }))
    {
        // Keep identities, roles and port lookups. These coordinates are
        // exclusively for drawing the inventory, never physical placement.
        bInventory = true;
        for (auto& P : Parts)
        {
            P.Caption = P.Id == Scope && !Crumbs.IsEmpty() ? CrumbCaption(Crumbs.Num() - 1)
                : FBranch{P.Id, P.Role, {}}.Caption(P.Id == Scope ? FString() : Scope);
            P.PositionKind = TEXT("illustrative");
        }
        Arrange(*this);
        return;
    }
    if (!Parts.IsEmpty() && (!bShell || Branches.IsEmpty()))
    {
        FoldDiagram(*this);
        return;
    }
    if (Branches.IsEmpty() && (Scope.IsEmpty() || !Next.IsEmpty())) return;
    const auto Facility = [](const FBranch& B) {
        return B.Kind == TEXT("datacenter") || B.Kind == TEXT("hall") || B.Kind == TEXT("row");
    };
    bFacility = Branches.ContainsByPredicate(Facility) ||
        (!Crumbs.IsEmpty() && Facility(Crumbs.Last())) ||
        (Crumbs.Num() > 1 && Facility(Crumbs.Last(1)) && Branches.IsEmpty());
    const FString Owner = Text(Interior, TEXT("owner"));
    TMap<FString, FJson> Facts;
    for (const auto& V : Items(Interior, TEXT("components")))
    {
        const auto Fact = V->AsObject();
        const FString Local = Text(Fact, TEXT("id"));
        if (!Local.IsEmpty()) Facts.Add(Local, Fact);
    }
    Parts.Reset();
    auto Add = [&](const FBranch& Branch)
    {
        FPart& P = Parts.AddDefaulted_GetRef();
        P.Id = Branch.Id;
        P.Owner = Scope;
        P.Below = Branch.Below;
        P.Kind = TEXT("component");
        P.Role = Branch.Kind.IsEmpty() ? TEXT("assembly") : Branch.Kind;
        P.Caption = P.Id != Scope ? Branch.Caption(Scope)
            : Crumbs.IsEmpty() ? Branch.Caption({}) : CrumbCaption(Crumbs.Num() - 1);
        P.Name = P.Caption;
        P.PositionKind = TEXT("illustrative");
        FString Local = P.Id;
        if (!Owner.IsEmpty() && Local.RemoveFromStart(Owner + TEXT("/"), ESearchCase::CaseSensitive))
            P.Facts = Facts.FindRef(Local);
    };
    for (const FBranch& B : Branches) Add(B);
    if (Parts.IsEmpty()) Add({Scope, Crumbs.IsEmpty() ? FString() : Crumbs.Last().Kind, TEXT("0")});
    Arrange(*this);
    if (bFacility) for (auto& P : Parts)
    {
        P.Size.Z = P.Size.Y * (P.Role == TEXT("hall") ? .52 : .36);
        P.Center.Z = .5 * P.Size.Z;
    }
    if (!Owner.IsEmpty()) Connect(*this, Owner, Facts);
}
}
