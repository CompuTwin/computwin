#include "ViewerModel.h"

namespace CT
{
FJson Object(const FJson& Parent, const TCHAR* Key)
{
    const FJson* Value = nullptr;
    return Parent && Parent->TryGetObjectField(Key, Value) ? *Value : nullptr;
}

const FValues& Items(const FJson& Parent, const TCHAR* Key)
{
    static const FValues Empty;
    const FValues* Array = nullptr;
    return Parent && Parent->TryGetArrayField(Key, Array) ? *Array : Empty;
}

FString Text(const FJson& Parent, const TCHAR* Key)
{
    FString Result;
    if (Parent) Parent->TryGetStringField(Key, Result);
    return Result;
}

double Number(const FJson& Parent, const TCHAR* Key, double Fallback)
{
    double Value;
    return Parent && Parent->TryGetNumberField(Key, Value) && FMath::IsFinite(Value) ? Value : Fallback;
}

FString Join(const FString& Scope, const FString& Local)
{
    return Local.IsEmpty() ? Scope : Scope.IsEmpty() ? Local : Scope + TEXT("/") + Local;
}

bool IsLocalApi(const FString& Url)
{
    const FString Prefix = TEXT("http://127.0.0.1:");
    const FString Port = Url.Mid(Prefix.Len());
    if (!Url.StartsWith(Prefix, ESearchCase::CaseSensitive) || Port.IsEmpty() || Port.Len() > 5)
        return false;
    for (TCHAR C : Port) if (C < '0' || C > '9') return false;
    return FCString::Atoi(*Port) > 0 && FCString::Atoi(*Port) <= 65535;
}

static FVector World(double X, double Y, double Z)
{
    return FVector(-Z, X, Y) * 100.0;
}

static bool Vector(const FValues& V, FVector& Result)
{
    double X, Y, Z;
    if (V.Num() != 3 || !V[0]->TryGetNumber(X) || !V[1]->TryGetNumber(Y)
        || !V[2]->TryGetNumber(Z)) return false;
    Result = World(X, Y, Z);
    return !Result.ContainsNaN();
}

static bool Coordinates(const FJson& Data, FVector& Result, const TCHAR* Prefix = TEXT(""))
{
    double X, Y, Z;
    if (!Data || !Data->TryGetNumberField(FString(Prefix) + TEXT("x"), X)
        || !Data->TryGetNumberField(FString(Prefix) + TEXT("y"), Y)
        || !Data->TryGetNumberField(FString(Prefix) + TEXT("z"), Z)) return false;
    Result = World(X, Y, Z);
    return !Result.ContainsNaN();
}

static FQuat Yaw(const FJson& Data)
{
    return FRotator(0, -Number(Data, TEXT("rotation_udeg")) / 1.e6, 0).Quaternion();
}

static bool Frame(const FJson& Data, int64 Index, FTransform& Result)
{
    FVector Offset, Step = FVector::ZeroVector;
    if (!Vector(Items(Data, TEXT("offset_m")), Offset)) return false;
    if (Index && !Vector(Items(Data, TEXT("step_m")), Step)) return false;
    Result = FTransform(Yaw(Data), Offset + Step * double(Index));
    return !Result.ContainsNaN();
}

FBox FPart::Bounds() const
{
    return FBox(-Size * 0.5, Size * 0.5).TransformBy(FTransform(Rotation, Center));
}

FTransform FPart::BodyTransform(const FBox& Bounds, bool bBlender) const
{
    // Interchange keeps width along X and the authored front facing +Y.
    // Normalize the actual imported pivot and dimensions to the engine's box.
    const FQuat Basis = bBlender ? FRotator(0, 90, 0).Quaternion() : FQuat::Identity;
    const FVector Target = bBlender ? FVector(Size.Y, Size.X, Size.Z) : Size;
    FBox Fit = Bounds;
    if (bBlender && Kind == TEXT("rack"))
    {
        // Fit the mounting opening, leaving the decorative top and bottom
        // outside the equipment span. Fractions come from the GLB vertices
        // of Cabinet.Plinth/Crown and Frame.Base/Top in the shared meshes.
        const double Height = Bounds.GetSize().Z;
        if (Body == TEXT("rack_cabinet"))
        {
            Fit.Min.Z += Height * (9. / 210.);
            Fit.Max.Z -= Height * (7. / 210.);
        }
        else if (Body.EndsWith(TEXT("_nvl72")))
        {
            Fit.Min.Z += Height * (6. / 223.6);
            Fit.Max.Z -= Height * (4.4 / 223.6);
        }
    }
    const FVector Scale = Target / Fit.GetSize();
    const FQuat R = Rotation * Basis;
    return FTransform(R, Center - R.RotateVector(Fit.GetCenter() * Scale), Scale);
}

static FString BodyName(const FPart& Part, const FJson& Row)
{
    if (Part.Kind == TEXT("rack"))
    {
        const FString Type = Text(Row, TEXT("rack_type")).ToLower().Replace(TEXT("-"), TEXT("_"));
        for (const TCHAR* Family : {TEXT("gb200"), TEXT("gb300"), TEXT("vera_rubin")})
        {
            const FString Key = FString(Family) + TEXT("_nvl72");
            if (Type == Key || Type == TEXT("nvidia_") + Key || Type == Family)
                return TEXT("rack_") + Key;
        }
        return TEXT("rack_cabinet");
    }
    if (Part.Kind != TEXT("device")) return {};
    if (Part.Role == TEXT("compute"))
        return Number(Row, TEXT("height_u")) >= 4 ? TEXT("gpu_server_4u") : TEXT("server_2u");
    if (Part.Role == TEXT("switch") || Part.Role == TEXT("nv_switch") || Part.Role == TEXT("nvswitch"))
        return TEXT("switch_1u");
    return {};
}

static bool ReadRecords(const FJson& Records, const FString& Owner, const FTransform& Pose,
                        const FJson& Run, int64 Index, FPage& Page)
{
    if (!Records) return false;
    for (const TCHAR* Key : {TEXT("racks"), TEXT("devices"), TEXT("panels"),
                              TEXT("rack_equipment"), TEXT("unplaced_devices")})
    {
        const FString Family(Key);
        const bool bRack = Family == TEXT("racks");
        const bool bPanel = Family == TEXT("panels");
        const FValues* Rows;
        if (!Records->TryGetArrayField(Key, Rows)) return false;
        for (const auto& Value : *Rows)
        {
            const FJson Row = Value->AsObject();
            FPart Part;
            FString Local;
            if (!Row || !Row->TryGetStringField(bRack || bPanel ? TEXT("id") : TEXT("path"), Local))
                return false;
            Part.Id = Join(Owner, Local);
            if (Part.Id.IsEmpty()) return false;
            // Equipment supplied by a cabinet layout may belong to a
            // placement deeper than the cabinet (e.g. a computer in a tray).
            if (!Row->TryGetStringField(TEXT("owner"), Part.Owner)) Part.Owner = Owner;
            Part.Kind = bRack ? TEXT("rack") : bPanel ? TEXT("panel") :
                Family == TEXT("rack_equipment") ? TEXT("rack_equipment") : TEXT("device");
            Part.Role = Text(Row, TEXT("node_kind"));
            if (Part.Role.IsEmpty()) Part.Role = Part.Kind;
            Part.Rack = Text(Row, TEXT("rack_id"));
            if (Row->HasTypedField<EJson::String>(TEXT("rack_id")) && Part.Rack.IsEmpty())
                Part.Rack = Owner;
            Part.Name = Text(Row, TEXT("name"));
            Part.Ports = int32(Number(Row, TEXT("num_ports")));
            Part.PositionKind = Text(Row, TEXT("position_kind"));
            if (Family == TEXT("unplaced_devices"))
            {
                Part.PositionKind = TEXT("unplaced");
                Page.Parts.Add(MoveTemp(Part));
                continue;
            }

            FVector LocalCenter;
            if (bRack)
            {
                Part.Size = FVector(Number(Row, TEXT("depth")), Number(Row, TEXT("width")),
                                    Number(Row, TEXT("height"))) * 100;
                if (!Coordinates(Row, LocalCenter)) return false;
                LocalCenter.Z += Part.Size.Z / 2;
            }
            else
            {
                const FJson Bounds = Object(Row, TEXT("bounds"));
                const FJson Size = Object(Bounds, TEXT("size"));
                if (!Coordinates(Object(Bounds, TEXT("center")), LocalCenter)) return false;
                Part.Size = FVector(Number(Size, TEXT("z")), Number(Size, TEXT("x")),
                                    Number(Size, TEXT("y"))) * 100;
            }
            if (!Part.Placed() || Part.Size.ContainsNaN()) return false;
            Part.Center = Pose.TransformPosition(LocalCenter);
            Part.Rotation = Pose.GetRotation() * Yaw(Row);
            if (Part.PositionKind == TEXT("diagram"))
            {
                // A template omits the per-placement rack owner and device
                // elevation. Ask for that placement instead of stacking copies.
                FJson Shift = Object(Run ? Run : Row, TEXT("diagram_frame"));
                if (Run && (!bRack || !Shift))
                {
                    Page.Resolve.AddUnique(Owner);
                    continue;
                }
                if (Shift)
                {
                    FTransform Display;
                    if (!Frame(Shift, Index, Display)) return false;
                    Part.Center += Display.GetTranslation();
                }
            }
            Part.Body = BodyName(Part, Row);
            Page.Parts.Add(MoveTemp(Part));
        }
    }
    return true;
}

bool FPage::Read(const FJson& Doc, const FString& Scope, int64 Offset, bool bShowChildren, FString& Error)
{
    *this = FPage();
    Error = TEXT("Invalid viewer layout for ") + (Scope.IsEmpty() ? TEXT("root") : Scope);
    FTransform WorldFrame;
    FString Actual;
    if (Offset < 0 || Offset > MAX_int64 - Window || !Doc || Text(Doc, TEXT("format")) != TEXT("computwin.viewer-layout.v1")
        || Text(Doc, TEXT("units")) != TEXT("m") || !Doc->TryGetStringField(TEXT("scope"), Actual)
        || Actual != Scope || !Frame(Object(Doc, TEXT("frame")), 0, WorldFrame)
        || !Object(Doc, TEXT("page")) || !ReadRecords(Object(Doc, TEXT("records")), Scope,
                                                      WorldFrame, nullptr, 0, *this)) return false;
    Next = Text(Object(Doc, TEXT("page")), TEXT("next_cursor"));
    Instances = Text(Object(Doc, TEXT("counts")), TEXT("instances"));
    Cables = Text(Object(Doc, TEXT("counts")), TEXT("cable"));
    if (bShowChildren)
    {
        Interior = Object(Doc, TEXT("interior"));
        FString Ancestor;
        for (const auto& Value : Items(Interior, TEXT("chain")))
        {
            const FJson Row = Value->AsObject();
            const FString Id = Text(Row, TEXT("address"));
            if (Id.IsEmpty() || (Id != Scope && !Scope.StartsWith(Id + TEXT("/"), ESearchCase::CaseSensitive))
                || (!Ancestor.IsEmpty() && !Id.StartsWith(Ancestor + TEXT("/"), ESearchCase::CaseSensitive)))
                return false;
            Crumbs.Add({Id, Text(Row, TEXT("kind")), {}});
            Ancestor = Id;
        }
        if (Interior && Scope != Ancestor) return false;
        const FJson Terms = Object(Doc, TEXT("terms"));
        const FValues* Runs;
        if (!Terms || !Doc->TryGetArrayField(TEXT("runs"), Runs)) return false;
        for (const auto& V : *Runs)
        {
            const FJson Run = V->AsObject();
            const FString Pattern = Text(Run, TEXT("address"));
            const FJson Template = Object(Terms, *Text(Run, TEXT("term")));
            int64 Count, First;
            if (!Run || !Template || Pattern.IsEmpty() || !Run->TryGetNumberField(TEXT("count"), Count)
                || !Run->TryGetNumberField(TEXT("first"), First) || Count < 1 || First < 0
                || Count > MAX_int64 - Children || Count > MAX_int64 - First
                || (Count > 1 && !Pattern.Contains(TEXT("{}")))) return false;
            // Connections are reached via ports and traces, not empty child
            // pages. Keep them out of the window of navigable placements.
            const FString Kind = Text(Run, TEXT("kind"));
            if ((Kind == TEXT("cable") || Kind == TEXT("internal_link") || Kind == TEXT("shared_bus"))
                && Text(Run, TEXT("below")) == TEXT("0")) continue;
            const int64 Start = FMath::Max<int64>(0, Offset - Children);
            const int64 End = FMath::Min<int64>(Count, Offset + Window - Children);
            Children += Count;
            for (int64 I = Start; I < End; ++I)
            {
                const FString Id = Pattern.Replace(TEXT("{}"), *LexToString(First + I));
                FTransform Relative;
                if (!Frame(Object(Run, TEXT("frame")), I, Relative)) return false;
                Branches.Add({Id, Kind, Text(Run, TEXT("below"))});
                if (!ReadRecords(Object(Template, TEXT("records")), Id, Relative * WorldFrame,
                                 Run, I, *this)) return false;
            }
        }
        // The scoped page supplies real world-space layouts for the cabinets
        // in this window. Their equipment may live several modules below them.
        // Do not apply the parent or diagram transform a second time.
        for (const auto& Value : Items(Interior, TEXT("rack_layouts")))
        {
            const FJson Layout = Value->AsObject();
            const FString Id = Text(Layout, TEXT("address"));
            if (Id.IsEmpty() || (!Scope.IsEmpty() && Id != Scope &&
                !Id.StartsWith(Scope + TEXT("/"), ESearchCase::CaseSensitive))) return false;
            // A generated row can defer all of its cabinets to one lookup.
            // Resolve then holds the row address, not each cabinet ID.
            const bool bDeferred = Resolve.ContainsByPredicate([&](const FString& Owner) {
                return Id == Owner || Id.StartsWith(Owner + TEXT("/"), ESearchCase::CaseSensitive);
            });
            if (Id != Scope && !bDeferred &&
                !Parts.ContainsByPredicate([&](const FPart& P) { return P.Kind == TEXT("rack") && P.Id == Id; }) &&
                !Branches.ContainsByPredicate([&](const FBranch& B) { return B.Id == Id; })) continue;
            FPage Cabinet;
            if (!ReadRecords(Object(Layout, TEXT("records")), Id, FTransform::Identity,
                             nullptr, 0, Cabinet)) return false;
            for (FPart& Part : Cabinet.Parts)
            {
                Resolve.Remove(Part.Id);
                Parts.Add(MoveTemp(Part));
            }
            LoadedRacks.Add(Id);
        }
    }
    Error.Reset();
    return true;
}

// Pick in the authored box frame. A rack's enclosing shell must not mask
// its own contents, or expose devices inside another rack behind it.
FString Pick(const TArray<FPart>& Parts, const FVector& Start, const FVector& Direction)
{
    const FPart* Device = nullptr;
    const FPart* Rack = nullptr;
    double PartT = DBL_MAX, RackT = DBL_MAX;
    for (const FPart& Part : Parts)
    {
        if (!Part.Placed()) continue;
        const FVector Ray = Part.Rotation.UnrotateVector(Direction);
        const FVector Eye = Part.Rotation.UnrotateVector(Start - Part.Center);
        double Near = 0, Far = DBL_MAX;
        for (int I = 0; I < 3; ++I)
        {
            const double Half = Part.Size[I] / 2;
            if (FMath::Abs(Ray[I]) < 1.e-10)
            {
                if (FMath::Abs(Eye[I]) > Half) Far = -1;
                continue;
            }
            const double A = (-Half - Eye[I]) / Ray[I], B = (Half - Eye[I]) / Ray[I];
            Near = FMath::Max(Near, FMath::Min(A, B));
            Far = FMath::Min(Far, FMath::Max(A, B));
        }
        if (Far < Near) continue;
        const bool bRack = Part.Kind == TEXT("rack");
        double& T = bRack ? RackT : PartT;
        if (Near < T)
        {
            T = Near;
            (bRack ? Rack : Device) = &Part;
        }
    }
    if (Rack && (!Device || (RackT < PartT && Device->Rack != Rack->Id
                             && !Device->Id.StartsWith(Rack->Id + TEXT("/"), ESearchCase::CaseSensitive))))
        return Rack->Id;
    return Device ? Device->Id : FString();
}
}

namespace CT
{
bool FTrace::Read(const FJson& Doc, const FString& From, const FString& To)
{
    if (Text(Object(Doc, TEXT("from")), TEXT("path")) != From ||
        Text(Object(Doc, TEXT("to")), TEXT("path")) != To) return false;
    FTrace Result;
    FString Previous = From;
    for (const auto& V : Items(Doc, TEXT("hops")))
    {
        const FJson Row = V->AsObject();
        FHop Hop;
        Hop.From = Text(Row, TEXT("from_path"));
        Hop.To = Text(Row, TEXT("to_path"));
        Hop.Source = Text(Row, TEXT("from_entity"));
        Hop.Target = Text(Row, TEXT("to_entity"));
        Hop.Relation = Text(Row, TEXT("relation"));
        if (Previous != Hop.From || Hop.To.IsEmpty() || Hop.Relation.IsEmpty()) return false;
        Previous = Hop.To;
        for (const auto& Value : Items(Row, TEXT("cable_ids")))
        {
            FString Id;
            if (!Value->TryGetString(Id) || Id.IsEmpty()) return false;
            Hop.Cables.Add(Id);
            Result.CableIds.AddUnique(Id);
        }
        Result.Hops.Add(MoveTemp(Hop));
    }
    if (Previous != To || Result.Hops.IsEmpty()) return false;
    const FJson Totals = Object(Doc, TEXT("totals"));
    const double Nm = Number(Totals, TEXT("cable_length_nm"), -1);
    Result.Summary = FString::Printf(TEXT("%d hops"), Result.Hops.Num());
    if (Nm >= 0) Result.Summary += FString::Printf(TEXT("   /   %.3g m of cable"), Nm * 1.e-9);
    *this = MoveTemp(Result);
    return true;
}

void FTrace::ReadRoutes(const FJson& Doc)
{
    for (const auto& V : Items(Doc, TEXT("cables")))
    {
        const FJson Row = V->AsObject();
        const FString Id = Text(Row, TEXT("cable_id"));
        const FJson Routing = Object(Row, TEXT("routing"));
        const FString Kind = Text(Routing, TEXT("kind"));
        if (!CableIds.Contains(Id) ||
            (Kind != TEXT("assigned_pathway") && Kind != TEXT("layout_guidance"))) continue;
        FVector A, B;
        if (!Coordinates(Row, A, TEXT("a")) || !Coordinates(Row, B, TEXT("b"))) continue;
        TArray<FVector> Points;
        for (const auto& Point : Items(Routing, TEXT("points")))
        {
            FVector Next;
            if (Point->Type != EJson::Array || !Vector(Point->AsArray(), Next))
            {
                Points.Reset();
                break;
            }
            Points.Add(Next);
        }
        if (Points.Num() >= 2 && Points[0].Equals(A, 0.01) && Points.Last().Equals(B, 0.01))
            Routes.Add(Id, MoveTemp(Points));
    }
}
}
