#include "ViewerController.h"
#include "ViewerBoard.h"
#include "ViewerPanel.h"
#include "ViewerSession.h"
#include "Camera/CameraActor.h"
#include "Camera/CameraComponent.h"
#include "Components/InstancedStaticMeshComponent.h"
#include "Components/LineBatchComponent.h"
#include "Components/PointLightComponent.h"
#include "Engine/GameViewportClient.h"
#include "Engine/StaticMesh.h"
#include "Engine/World.h"
#include "InputKeyEventArgs.h"
#include "Materials/MaterialInterface.h"
#include "UnrealClient.h"
#if WITH_EDITOR
#include "ShaderCompiler.h"
#endif

namespace
{
template <typename T>
T* Component(AActor* Owner)
{
    T* Part = NewObject<T>(Owner);
    Owner->AddInstanceComponent(Part);
    Part->SetMobility(EComponentMobility::Movable);
    Part->RegisterComponent();
    return Part;
}

FString MeshPath(const FString& Name)
{
    if (Name.IsEmpty()) return TEXT("/Engine/BasicShapes/Cube.Cube");
    return FString::Printf(TEXT("/Game/Bodies/%s/%s/StaticMeshes/%s.%s"), *Name, *Name, *Name, *Name);
}

bool WideLayout(const FBox& Bounds)
{
    const FVector Size = Bounds.GetSize();
    return FMath::Max(Size.X, Size.Y) > 3 * Size.Z;
}

UPointLightComponent* Light(AActor* Stage, const FVector& Center, double Scale, FVector Offset,
                            float Lumens, FLinearColor Color, bool bShadow, float Specular)
{
    UPointLightComponent* Lamp = Component<UPointLightComponent>(Stage);
    Lamp->SetWorldLocation(Center + Offset * Scale);
    Lamp->SetIntensityUnits(ELightUnits::Lumens);
    Lamp->SetIntensity(Lumens * Scale * Scale);
    Lamp->SetLightColor(Color, false);
    Lamp->SetAttenuationRadius(900 * Scale);
    Lamp->SetSourceRadius(32 * Scale);
    Lamp->SetSpecularScale(Specular);
    Lamp->SetCastShadows(bShadow);
    return Lamp;
}
}

void AViewerController::BeginPlay()
{
    Super::BeginPlay();
    bAutoManageActiveCameraTarget = false;
    bShowMouseCursor = true;
    ViewCamera = GetWorld()->SpawnActor<ACameraActor>();
    ViewCamera->GetCameraComponent()->SetConstraintAspectRatio(false);
    ViewCamera->GetCameraComponent()->SetFieldOfView(57);
    auto& Settings = ViewCamera->GetCameraComponent()->PostProcessSettings;
    Settings.bOverride_AutoExposureBias = true;
    Settings.AutoExposureBias = -.8f;
    SetViewTarget(ViewCamera);

    const TCHAR* Args = FCommandLine::Get();
    FString Api, Scope;
    FParse::Value(Args, TEXT("-CTApi="), Api);
    FParse::Value(Args, TEXT("-CTScope="), Scope);
    FParse::Value(Args, TEXT("-CTSelect="), InitialSelection);
    FParse::Value(Args, TEXT("-CTFrom="), InitialFrom);
    FParse::Value(Args, TEXT("-CTTo="), InitialTo);
    bAutoPlay = FParse::Param(Args, TEXT("CTPlay"));
    FParse::Value(Args, TEXT("-CTCapture="), Capture);
    Model = MakeShared<CT::FSession>(Api);
    if (UGameViewportClient* Viewport = GetWorld()->GetGameViewport())
    {
        SAssignNew(Panel, SViewerPanel, this, Model);
        Viewport->AddViewportWidgetContent(Panel.ToSharedRef());
        SetInputMode(FInputModeGameAndUI().SetHideCursorDuringCapture(false)
                     .SetLockMouseToViewportBehavior(EMouseLockMode::DoNotLock));
    }
    Model->Open({Scope, 0, {}}, false, Scope.IsEmpty());
}

void AViewerController::EndPlay(const EEndPlayReason::Type Reason)
{
    if (Panel && GetWorld()->GetGameViewport())
        GetWorld()->GetGameViewport()->RemoveViewportWidgetContent(Panel.ToSharedRef());
    Panel.Reset();
    Model.Reset();
    Super::EndPlay(Reason);
}

void AViewerController::Rebuild()
{
    if (Stage) Stage->Destroy();
    Stage = GetWorld()->SpawnActor<AActor>();
    Lines = Component<ULineBatchComponent>(Stage);
    SceneBox.Init();
    VisibleRacks.Reset();
    if (Model->Scene.Illustrative()) SceneBox = CT::DrawInterior(Stage, Model->Scene);
    TMap<FString, TArray<const CT::FPart*>> Groups;
    for (const CT::FPart& Part : Model->Scene.Parts)
    {
        if (!Part.Placed() || Part.Symbol()) continue;
        if (Part.Kind == TEXT("rack")) VisibleRacks.Add(Part.Id);
        SceneBox += Part.Bounds();
        Groups.FindOrAdd(Part.Body).Add(&Part);
    }
    for (const auto& Group : Groups)
    {
        UStaticMesh* Mesh = LoadObject<UStaticMesh>(nullptr, *MeshPath(Group.Key));
        const bool bBody = Mesh && !Group.Key.IsEmpty();
        if (!Mesh)
        {
            Model->Status = TEXT("Missing hardware assets. Rebuild with apps/unreal/view --build.");
            Mesh = LoadObject<UStaticMesh>(nullptr, *MeshPath({}));
        }
        if (!Mesh || Mesh->GetBoundingBox().GetSize().GetMin() <= 0) continue;
        const FBox Box = Mesh->GetBoundingBox();
        TArray<FTransform> Transforms;
        Transforms.Reserve(Group.Value.Num());
        for (const CT::FPart* Part : Group.Value)
        {
            const FTransform Fit = Part->BodyTransform(Box, bBody);
            Transforms.Add(Fit);
            // Keep the floor below the trim without changing model picks.
            if (Part->Kind == TEXT("rack")) SceneBox += Box.TransformBy(Fit);
        }
        auto* Batch = Component<UInstancedStaticMeshComponent>(Stage);
        Batch->SetLightingChannels(true, true, false);
        Batch->SetCollisionEnabled(ECollisionEnabled::NoCollision);
        Batch->SetCanEverAffectNavigation(false);
        Batch->SetStaticMesh(Mesh);
        Batch->AddInstances(Transforms, false, true, false);
    }
    if (!SceneBox.IsValid) return;
    const double Scale = FMath::Max(SceneBox.GetSize().GetMax() / 200.0, 0.1);
    const FVector Center = SceneBox.GetCenter();
    auto* Floor = Component<UStaticMeshComponent>(Stage);
    Floor->SetVisibility(!Model->Scene.bIsolated);
    Floor->SetCollisionEnabled(ECollisionEnabled::NoCollision);
    Floor->SetStaticMesh(LoadObject<UStaticMesh>(nullptr, *MeshPath({})));
    Floor->SetWorldLocation(FVector(Center.X, Center.Y, SceneBox.Min.Z - 3.2 * Scale));
    Floor->SetWorldScale3D(FVector(80, 80, 0.06) * Scale);
    UMaterialInterface* Material = LoadObject<UMaterialInterface>(nullptr,
        TEXT("/Game/Bodies/rack_cabinet/rack_cabinet/Materials/Graphite_powder-coated_steel.Graphite_powder-coated_steel"));
    if (Material) Floor->SetMaterial(0, Material);
    const bool bWide = !Model->Scene.Illustrative() && WideLayout(SceneBox);
    const float Specular = Model->Scene.Illustrative() || bWide ? .04f : 1.f;
    ViewCamera->GetCameraComponent()->PostProcessSettings.AutoExposureBias =
        Model->Scene.Illustrative() ? -1.45f : -.8f;
    Light(Stage, Center, Scale, {-230, -155, 155}, 3400, {.85f, .94f, 1}, true, Specular);
    Light(Stage, Center, Scale, {-185, 180, 30}, 1450, {.70f, .82f, 1}, false, Specular);
    Light(Stage, Center, Scale, {170, 80, 150}, 2900, {.60f, .78f, 1}, true, Specular);
    // Lift the cabinets against the floor without adding glare to the floor.
    if (bWide) Light(Stage, Center, Scale, {-65, 20, 180}, 9500, {.88f, .95f, 1}, false, .45f)
        ->SetLightingChannels(false, true, false);
    Home();
    EntryTime = .38;
}

void AViewerController::Home()
{
    if (!SceneBox.IsValid) return;
    EntryTime = 0;
    Target = SceneBox.GetCenter();
    const bool bBoard = Model->Scene.Illustrative();
    Azimuth = bBoard && !Model->Scene.bFacility ? -7 : -20;
    Elevation = Model->Scene.bFacility ? 36 : bBoard ? 62 : 10;
    Distance = FMath::Max(30., SceneBox.GetSize().GetMax() * (bBoard ? 1.87 : 2.32));
    if (!bBoard && WideLayout(SceneBox))
    {
        // Keep the long side across the screen and separate adjacent rows.
        Azimuth = SceneBox.GetSize().Y >= SceneBox.GetSize().X ? -12 : 78;
        Elevation = 50;
        Distance = FMath::Max(30., SceneBox.GetSize().GetMax() * 1.94);
    }
    UpdateCamera();
}

void AViewerController::Focus(const FString& Id)
{
    const CT::FPart* Part = Model->Find(Id);
    if (!Part || !Part->Placed()) return;
    Target = Part->Center;
    Azimuth = Part->Rotation.Rotator().Yaw - 14;
    Elevation = Part->Symbol() ? 58 : 7;
    Distance = Part->Size.GetMax() * 2.25;
    UpdateCamera();
}

void AViewerController::UpdateCamera()
{
    const FRotator Rotation(-Elevation, Azimuth, 0);
    const double ZoomIn = 1 + .22 * FMath::Square(EntryTime / .38);
    ViewCamera->SetActorLocationAndRotation(Target - Rotation.Vector() * Distance * ZoomIn, Rotation);
    if (Model && Lines) Overlay();
}

void AViewerController::Orbit(FVector2D Delta, bool bPan)
{
    if (bPan)
    {
        int32 W, H;
        GetViewportSize(W, H);
        Target += (ViewCamera->GetActorUpVector() * Delta.Y - ViewCamera->GetActorRightVector() * Delta.X)
                  * (1.1 * Distance / FMath::Max(1, W));
    }
    else
    {
        Azimuth = FRotator::NormalizeAxis(Azimuth - Delta.X * .32);
        Elevation = FMath::Clamp(Elevation + Delta.Y * .28, -85., 89.);
    }
    UpdateCamera();
}

void AViewerController::Zoom(double Steps)
{
    Distance = FMath::Clamp(Distance * FMath::Pow(.83, Steps), 2., 1.e10);
    UpdateCamera();
}

void AViewerController::PickAt(FVector2D Pixel, bool bFocus)
{
    FVector Eye, Ray;
    if (!DeprojectScreenPositionToWorld(Pixel.X, Pixel.Y, Eye, Ray)) return;
    FString Id = CT::Pick(Model->Scene.Parts, Eye, Ray);
    if (Id.IsEmpty())
    {
        // A tiny cabinet can fit between two screen pixels. Let its visible
        // marker take the click if the ray missed all physical geometry.
        double Best = 6;
        for (const CT::FPart& Part : Model->Scene.Parts)
        {
            FVector2D Center;
            if (!Part.NeedsMarker(Distance, VisibleRacks) ||
                !ProjectWorldLocationToScreen(Part.Center, Center)) continue;
            const double D = FVector2D::Distance(Pixel, Center);
            if (D < Best)
            {
                Best = D;
                Id = Part.Id;
            }
        }
    }
    Model->Select(Id);
    if (bFocus)
    {
        if (Model->CanEnter(Model->Selected)) Model->Enter(Model->Selected);
        else Focus(Model->Selected);
    }
}

bool AViewerController::InputKey(const FInputKeyEventArgs& Params)
{
    if (Model && Params.Event == IE_Pressed)
    {
        if (Params.Key == EKeys::Home) { Home(); return true; }
        if (Params.Key == EKeys::BackSpace) { Model->Back(); return true; }
        if (Params.Key == EKeys::Enter) { Model->Enter(Model->Selected); return true; }
        if (Params.Key == EKeys::F) { Focus(Model->Selected); return true; }
        if (Params.Key == EKeys::Escape)
        {
            if (!Model->From.IsEmpty() || !Model->To.IsEmpty()) Model->ClearPath();
            else Model->Select({});
            return true;
        }
    }
    return Super::InputKey(Params);
}

void AViewerController::Play(bool bEnable, int32 Hop)
{
    bPlaying = bEnable && !Model->Path.Hops.IsEmpty();
    if (Hop != INDEX_NONE || Model->ActiveHop == INDEX_NONE)
    {
        Elapsed = 0;
        Model->ActiveHop = Hop == INDEX_NONE ? 0 : Hop;
    }
    ++Model->InfoRevision;
}

void AViewerController::Overlay()
{
    if (!Lines) return;
    Lines->Flush();
    const FLinearColor Aqua(.08f, .95f, .8f), Amber(1.f, .52f, .08f);
    // Alternate shades along dense rows so adjacent markers do not merge
    // into one solid stripe at the overview scale.
    int32 Marker = 0;
    for (const CT::FPart& Part : Model->Scene.Parts)
        if (Part.NeedsMarker(Distance, VisibleRacks))
            Lines->DrawPoint(Part.Center, Marker++ % 2 ? FLinearColor(.04f, .43f, .62f) : Aqua,
                             2.5f, SDPG_Foreground, -1);
    auto Highlight = [&](const FString& Id, FLinearColor Color, float Width)
    {
        const CT::FPart* Part = Model->Find(Id);
        if (Part && Part->Placed())
            Lines->DrawBox(Part->Center, Part->Size / 2.0 + FVector(.4), Part->Rotation,
                           Color, -1, SDPG_Foreground, Width);
    };
    const CT::FTrace& Trace = Model->Path;
    TSet<FString> Devices;
    for (const CT::FHop& Hop : Trace.Hops)
    {
        Devices.Add(Hop.Source);
        Devices.Add(Hop.Target);
    }
    for (const FString& Id : Devices) Highlight(Id, Aqua, .45f);
    if (!Model->Scene.bIsolated && (!Model->Scene.Illustrative() || Model->Scene.Parts.Num() > 1))
        Highlight(Model->Selected, FLinearColor(.3f, .76f, 1.f), .65f);
    const CT::FHop* Current = Trace.Hops.IsValidIndex(Model->ActiveHop) ? &Trace.Hops[Model->ActiveHop] : nullptr;
    if (Current) Highlight(Current->Target, Amber, .85f);
    // Physical cable positions only belong in the model coordinate frame.
    if (Model->Scene.Illustrative()) return;
    for (const auto& Item : Trace.Routes)
    {
        const bool bActive = Current && Current->Cables.Contains(Item.Key);
        const TArray<FVector>& Points = Item.Value;
        for (int I = 1; I < Points.Num(); ++I)
            Lines->DrawLine(Points[I - 1], Points[I], bActive ? Amber : Aqua, SDPG_Foreground,
                            bActive ? 4.f : 2.f, -1);
    }
}

void AViewerController::PlayerTick(float DeltaTime)
{
    Super::PlayerTick(DeltaTime);
    if (!Model) return;
    const bool bNewScene = SceneRevision != Model->SceneRevision;
    if (bNewScene && !Model->bLoading)
    {
        SceneRevision = Model->SceneRevision;
        bPlaying = false;
        Rebuild();
        if (!InitialSelection.IsEmpty()) Model->Select(InitialSelection);
        if (!InitialFrom.IsEmpty() || !InitialTo.IsEmpty()) Model->Trace(InitialFrom, InitialTo);
        InitialSelection.Reset();
        InitialFrom.Reset();
        InitialTo.Reset();
    }
    if (EntryTime > 0)
    {
        EntryTime = FMath::Max(0., EntryTime - DeltaTime);
        UpdateCamera();
    }
    if (Model->Path.Hops.IsEmpty()) bPlaying = false;
    else if (bAutoPlay)
    {
        bAutoPlay = false;
        Play(true);
    }
    if (bPlaying && (Elapsed += DeltaTime) >= HopDuration)
    {
        Elapsed = 0;
        Model->ActiveHop = (Model->ActiveHop + 1) % Model->Path.Hops.Num();
        ++Model->InfoRevision;
    }
    if ((bNewScene && !Model->bLoading) || InfoRevision != Model->InfoRevision)
    {
        InfoRevision = Model->InfoRevision;
        Overlay();
        if (Panel) Panel->Refresh(bNewScene);
    }
    if (bNewScene || !Model->Idle()) Warmup = 0;
#if WITH_EDITOR
    if (!Capture.IsEmpty() && GShaderCompilingManager && GShaderCompilingManager->IsCompiling())
        Warmup = 0;
#endif
    if (bCapturing && !FScreenshotRequest::IsScreenshotRequested())
    {
        bCapturing = false;
        FPlatformMisc::RequestExit(false);
        return;
    }
    if (!Capture.IsEmpty() && !bCapturing && Model->Idle() && ++Warmup == 165)
    {
        if (!Model->Status.IsEmpty() || (!Model->Selected.IsEmpty() && !Model->Find(Model->Selected))
            || (!Model->From.IsEmpty() && !Model->To.IsEmpty() && Model->Path.Hops.IsEmpty()))
        {
            UE_LOG(LogTemp, Error, TEXT("Cannot capture selection '%s'. %s %s"),
                   *Model->Selected, *Model->Status, *Model->PathStatus);
            FPlatformMisc::RequestExit(false);
            return;
        }
        FScreenshotRequest::RequestScreenshot(Capture, true, false);
        UE_LOG(LogTemp, Display, TEXT("CompuTwin capture %s: %s, %d ports, %d hops, %d routes, active hop %d"),
               *Capture, *Model->Selected, Model->Ports.Num(), Model->Path.Hops.Num(),
               Model->Path.Routes.Num(), Model->ActiveHop + 1);
        bCapturing = true;
    }
}
