#include "ViewerBoard.h"
#include "ViewerModel.h"
#include "Components/InstancedStaticMeshComponent.h"
#include "Engine/StaticMesh.h"
#include "GameFramework/Actor.h"
#include "Materials/MaterialInstanceDynamic.h"

namespace CT
{
namespace
{
// Symbolic layers use one instanced batch per finish. Ornament is never
// enumerated, selectable or used as a source of component or port counts.
enum EFinish { Carbon, Mask, Foil, Gold, Alloy, Ceramic, Silicon, Jade, Cobalt, Violet, Glass, FinishCount };
const FLinearColor Palette[FinishCount] = {
    {.010f,.018f,.028f}, {.008f,.089f,.079f}, {.074f,.28f,.28f}, {.74f,.38f,.095f},
    {.44f,.51f,.58f}, {.043f,.066f,.098f}, {.023f,.075f,.14f}, {.055f,.65f,.48f},
    {.07f,.24f,.54f}, {.26f,.15f,.47f}, {.22f,.66f,.82f}
};

struct FArtwork
{
    TArray<FTransform> Batches[FinishCount];
    FTransform Base = FTransform::Identity;

    void Box(EFinish Finish, FVector At, FVector Size, float Angle = 0)
    {
        Batches[Finish].Emplace(Base.GetRotation() * FRotator(0, Angle, 0).Quaternion(),
            Base.TransformPosition(At), Size / 100.);
    }

    void Line(EFinish Finish, FVector A, FVector B, double Width)
    {
        const FVector Delta = B - A;
        if (Delta.Size() < .001) return;
        Box(Finish, (A + B) / 2, {Delta.Size() + Width * .5, Width, .13}, Delta.Rotation().Yaw);
    }

    void Board(const FPage& Page)
    {
        const double D = Page.BoardSize.X, W = Page.BoardSize.Y;
        const FString Kind = Page.Crumbs.IsEmpty() ? FString() : Page.Crumbs.Last().Kind;
        const bool bChip = Kind == TEXT("die") || Kind == TEXT("core") || Kind.EndsWith(TEXT("package"));
        const EFinish Surface = Page.bFacility ? Ceramic : bChip ? Silicon : Mask;
        Box(Carbon, {0,0,-3.5}, {D+3,W+3,3});
        Box(Page.bFacility ? Foil : Gold, {0,0,-2.05}, {D+1,W+1,.45});
        Box(Surface, {0,0,-1}, {D,W,2});
        for (int32 Side : {-1,1})
        {
            Box(Foil, {Side*(D/2-2),0,.075}, {.25,W-4,.15});
            Box(Foil, {0,Side*(W/2-2),.075}, {D-4,.25,.15});
            if (Page.bFacility) continue;
            // Alignment marks along the rim.
            for (int32 I = -8; I <= 8; ++I)
                Box(Gold, {Side*(D/2-3.3),I * W / 21.,.1}, {1.35,1.7,.2});
            for (int32 Other : {-1,1})
            {
                const FVector Corner(Side*(D/2-4.2), Other*(W/2-4.2), .18);
                Box(Alloy, Corner, {3.2,3.2,.36}, 45);
                Box(Carbon, Corner+FVector(0,0,.2), {1.65,1.65,.2}, 45);
            }
        }
        int32 Track = 0;
        for (const auto& Wire : Page.Wires)
        {
            auto Pin = [&](const FString& Id) {
                const FPart* P = Page.Parts.FindByPredicate([&](const FPart& Part) { return Part.Id == Id; });
                return FVector(P->Center.X, P->Center.Y, .2);
            };
            const FVector A = Pin(Wire.A), B = Pin(Wire.B);
            const EFinish Metal = Wire.Medium == TEXT("ddr") ? Gold : Jade;
            double Lane = (A.X + B.X) * .5;
            // Move longer schematic links into the margin when a component
            // would hide their middle section behind another symbol.
            if (FMath::IsNearlyEqual(A.X, B.X) && Page.Parts.ContainsByPredicate([&](const FPart& P)
                {
                    return FMath::Abs(P.Center.X - A.X) < P.Size.X * .5
                        && P.Center.Y > FMath::Min(A.Y, B.Y) && P.Center.Y < FMath::Max(A.Y, B.Y);
                }))
            {
                Lane = FMath::Sign(A.X == 0 ? 1. : A.X) * (D * .5 - 6 - (Track++ % 3) * 1.5);
            }
            const FVector Elbow(Lane, A.Y, .2), Turn(Lane, B.Y, .2);
            Line(Metal, A, Elbow, .78);
            Line(Metal, Elbow, Turn, .78);
            Line(Metal, Turn, B, .78);
        }
    }

    void Device(const FPart& P, bool bFacility)
    {
        Base = FTransform(P.Rotation, FVector(P.Center.X, P.Center.Y, 0));
        // Local factors keep every detail within the symbol's picking box.
        const auto Tile = [&](EFinish Finish, double X, double Y, double Z,
                              double D, double W, double H)
        {
            Box(Finish, FVector(X,Y,Z)*P.Size, FVector(D,W,H)*P.Size);
        };
        const FString& Role = P.Role;
        if (bFacility)
        {
            // Site overview uses building and service-enclosure silhouettes.
            // No cabinet population or equipment count is implied.
            const bool bHall = Role == TEXT("hall") || Role == TEXT("datacenter") || Role == TEXT("row");
            const double Span = bHall ? .97 : .67;
            Tile(Carbon, 0,0,.06, .97,Span,.12);
            Tile(bHall ? Alloy : Silicon, 0,0,.48, .91,Span-.05,.74);
            Tile(bHall ? Jade : Gold, 0,0,.82, .93,Span-.03,.055);
            Tile(Ceramic, 0,0,.89, .96,Span,.10);
            for (int32 I = 0; I < 13; ++I)
                Tile(Carbon, -.46,(I-6)*Span*.065,.47, .025,.018,.53);
            for (int32 Side : {-1,1})
                Tile(Foil, Side*.36,0,.965, .085,Span*.85,.07);
            return;
        }
        const bool bCore = Role == TEXT("core");
        const bool bDie = Role == TEXT("die") || Role == TEXT("network_asic");
        const bool bModule = Role == TEXT("memory_module");
        const bool bBoard = Role == TEXT("board") || Role == TEXT("assembly");
        const bool bSocket = Role == TEXT("socket");
        const bool bPackage = Role.EndsWith(TEXT("_package"));
        const EFinish Accent = Role == TEXT("gpu_package") ? Jade :
            Role == TEXT("pcie_switch") ? Violet : bCore || bDie ? Glass : Gold;

        Tile(Carbon, 0,0,.08, 1,1,.16);
        Tile(Accent, 0,0,.18, .98,.98,.055);
        Tile(bBoard || bPackage ? Mask : Ceramic, 0,0,.29, .97,.97,.19);
        if (bModule)
        {
            Tile(Gold, 0,0,.40, .93,.47,.10);
            Tile(Mask, 0,0,.67, .91,.34,.6);
            for (int32 Side : {-1,1})
                Tile(Carbon, 0,Side*.21,.72, .80,.15,.42);
            Tile(Jade, 0,0,.97, .92,.35,.06);
            return;
        }
        if (bCore || bDie)
        {
            Tile(Silicon, 0,0,.56, .95,.95,.36);
            // Metallic and dielectric layers give each silicon tile a distinct
            // surface, without assigning a function to unmodeled sub-blocks.
            for (int I = 0; I < 14; ++I)
            {
                const double X = -.396 + .061 * I;
                Tile(I % 3 == 0 ? Cobalt : Foil, X,-.237,.78, .048,.355,.095);
                Tile(I % 4 == 0 ? Violet : Cobalt, X,.07,.79, .048,.20,.115);
                Tile(I % 2 ? Glass : Foil, X,.324,.80, .044,.182,.12);
            }
            Tile(Accent, 0,-.044,.86, .86,.012,.12);
            Tile(Gold, 0,.201,.86, .86,.010,.12);
            Tile(Carbon, 0,0,.9, .25,.52,.17);
            return;
        }
        if (bBoard)
        {
            Tile(Mask, 0,0,.42, .98,.98,.13);
            for (int32 Sign : {-1,1})
            {
                Tile(Alloy, 0,Sign*.453,.65, .96,.034,.47);
                Tile(Carbon, Sign*.39,0,.58, .09,.79,.18);
                for (int I = 0; I < 20; ++I)
                    Tile(Gold, Sign*.39,(I-9.5)*.037,.69, .058,.013,.075);
                for (int I = 0; I < 12; ++I)
                    Tile(Foil, (I-5.5)*.045,Sign*.23,.51, .009,.29,.045);
            }
            Tile(Ceramic, 0,0,.63, .59,.30,.27);
            Tile(Jade, .235,0,.80, .018,.24,.06);
            return;
        }
        if (bSocket || bPackage)
        {
            Tile(Alloy, 0,0,.53, .87,.87,.29);
            Tile(Carbon, 0,0,.69, .77,.77,.11);
            Tile(bSocket ? Gold : Alloy, 0,0,.8, .685,.685,.17);
            if (bSocket)
            {
                for (int I = 0; I < 22; ++I)
                    Tile(Ceramic, (I-10.5)*.03,0,.89, .011,.65,.03);
                Tile(Alloy, 0,.447,.77, .82,.034,.13);
            }
            else
            {
                Tile(Ceramic, 0,0,.90, .29,.63,.04);
                Tile(Accent, .26,0,.91, .023,.53,.05);
            }
            return;
        }
        // Molded parts, controllers, storage and site-level abstract symbols.
        Tile(Carbon, 0,0,.64, .87,.86,.54);
        Tile(Ceramic, 0,0,.92, .78,.78,.11);
        Tile(Accent, .30,0,.98, .03,.69,.04);
        for (int Side : {-1,1})
            for (int I = -4; I <= 4; ++I)
                Tile(Alloy, I*.085,Side*.46,.47, .051,.075,.16);
    }

    void Build(AActor* Stage)
    {
        auto* Cube = LoadObject<UStaticMesh>(nullptr, TEXT("/Engine/BasicShapes/Cube.Cube"));
        auto* Material = LoadObject<UMaterialInterface>(nullptr, TEXT("/Game/Bodies/BoardSurface.BoardSurface"));
        if (!Cube || !Material) return;
        for (int I = 0; I < FinishCount; ++I)
        {
            if (Batches[I].IsEmpty()) continue;
            auto* Batch = NewObject<UInstancedStaticMeshComponent>(Stage);
            Stage->AddInstanceComponent(Batch);
            Batch->SetMobility(EComponentMobility::Movable);
            Batch->SetCanEverAffectNavigation(false);
            Batch->SetCollisionEnabled(ECollisionEnabled::NoCollision);
            Batch->SetStaticMesh(Cube);
            auto* Paint = UMaterialInstanceDynamic::Create(Material, Batch);
            Paint->SetVectorParameterValue(TEXT("Tint"), Palette[I]);
            Batch->SetMaterial(0, Paint);
            Batch->RegisterComponent();
            Batch->AddInstances(Batches[I], false, true, false);
        }
    }
};
}

FBox DrawInterior(AActor* Stage, const FPage& Page)
{
    FArtwork Art;
    if (!Page.bIsolated) Art.Board(Page);
    const FVector Extent(Page.BoardSize.X / 2 + 2, Page.BoardSize.Y / 2 + 2, 5);
    FBox Bounds(-Extent, Extent);
    for (const FPart& Part : Page.Parts)
    {
        Art.Device(Part, Page.bFacility);
        Bounds += Part.Bounds();
    }
    Art.Build(Stage);
    return Bounds;
}
}
