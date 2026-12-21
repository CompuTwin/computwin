#pragma once

#include "CoreMinimal.h"
#include "Dom/JsonObject.h"

namespace CT
{
using FJson = TSharedPtr<FJsonObject>;
using FValues = TArray<TSharedPtr<FJsonValue>>;
FJson Object(const FJson& Parent, const TCHAR* Key);
FString Text(const FJson& Parent, const TCHAR* Key);
const FValues& Items(const FJson& Parent, const TCHAR* Key);
double Number(const FJson& Parent, const TCHAR* Key, double Fallback = 0);
FString Join(const FString& Scope, const FString& Local);
bool IsLocalApi(const FString& Url);

// Coordinates below are Unreal world centimetres, Z up. An unplaced entity
// deliberately has no bounds. Its identity remains available in the explorer.
struct FPart
{
    FString Id, Kind, Role, Rack, PositionKind, Body, Owner, Name;
    FString Caption, Below;
    FJson Facts;
    TArray<FString> Connections;
    FVector Center = FVector::ZeroVector;
    FVector Size = FVector::ZeroVector;
    FQuat Rotation = FQuat::Identity;
    int32 Ports = 0;
    bool Placed() const { return Size.GetMin() > 0; }
    bool Symbol() const { return PositionKind == TEXT("illustrative"); }
    bool NeedsMarker(double Distance, const TSet<FString>& VisibleRacks) const
    {
        return Placed() && !Symbol() && Distance > 100 * Size.GetMax() &&
            (Kind == TEXT("rack") || !VisibleRacks.Contains(Rack));
    }
    FBox Bounds() const;
    FTransform BodyTransform(const FBox& MeshBounds, bool bBlender) const;
};

struct FBranch
{
    FString Id, Kind, Below;
    FString Caption(const FString& Parent) const;
};

struct FWire
{
    FString A, B, Medium, Id;
};

// Runs may describe millions of placements. Only expand a visible window.
// The server's opaque cursor pages local records independently of child runs.
constexpr int32 Window = 96;
struct FPage
{
    TArray<FPart> Parts;
    TArray<FBranch> Branches;
    TArray<FString> Resolve;
    TSet<FString> LoadedRacks;
    FJson Interior;
    TArray<FBranch> Crumbs;
    TArray<FWire> Wires;
    FVector2D BoardSize = FVector2D::ZeroVector;
    bool bFacility = false;
    bool bInventory = false;
    bool bIsolated = false;
    bool bFoldedDiagram = false;
    FPage Isolate(const FPart& Part) const;
    bool Illustrative() const { return BoardSize.X > 0; }
    FString CrumbCaption(int32 Index) const
    {
        return Crumbs[Index].Caption(Index ? Crumbs[Index-1].Id : FString());
    }
    void BuildInterior(const FString& Scope);
    FString Next, Instances, Cables;
    int64 Children = 0;
    bool Read(const FJson& Document, const FString& Scope, int64 Offset, bool bShowChildren,
              FString& Error);
};

struct FHop
{
    FString From, To, Source, Target, Relation;
    TArray<FString> Cables;
};
struct FTrace
{
    TArray<FHop> Hops;
    TMap<FString, TArray<FVector>> Routes;
    TArray<FString> CableIds;
    FString Summary;
    bool Read(const FJson& Document, const FString& From, const FString& To);
    void ReadRoutes(const FJson& Document);
};
FString Pick(const TArray<FPart>& Parts, const FVector& Start, const FVector& Direction);
}
