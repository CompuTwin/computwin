#pragma once

#include "CoreMinimal.h"
#include "GameFramework/PlayerController.h"
#include "ViewerController.generated.h"

class ACameraActor;
class SViewerPanel;
class ULineBatchComponent;
namespace CT { class FSession; }

UCLASS()
class AViewerController final : public APlayerController
{
    GENERATED_BODY()

public:
    virtual void BeginPlay() override;
    virtual void EndPlay(const EEndPlayReason::Type Reason) override;
    virtual void PlayerTick(float DeltaTime) override;
    virtual bool InputKey(const FInputKeyEventArgs& Params) override;

    void Home();
    void Focus(const FString& Id);
    void Orbit(FVector2D Delta, bool bPan);
    void Zoom(double Steps);
    void PickAt(FVector2D Pixel, bool bFocus);
    CT::FSession* Session() const { return Model.Get(); }
    void Play(bool bEnable, int32 Hop = INDEX_NONE);
    bool Playing() const { return bPlaying; }
    float HopFraction() const { return Elapsed / HopDuration; }

private:
    void Rebuild();
    void UpdateCamera();
    void Overlay();

    TSharedPtr<CT::FSession> Model;
    TSharedPtr<SViewerPanel> Panel;
    UPROPERTY() TObjectPtr<ACameraActor> ViewCamera;
    UPROPERTY() TObjectPtr<AActor> Stage;
    UPROPERTY() TObjectPtr<ULineBatchComponent> Lines;
    FBox SceneBox = FBox(ForceInit);
    TSet<FString> VisibleRacks;
    FVector Target = FVector::ZeroVector;
    double Distance = 500;
    double EntryTime = 0;
    double Azimuth = -20, Elevation = 9;
    int32 SceneRevision = -1, InfoRevision = -1;
    static constexpr float HopDuration = .8f;
    bool bPlaying = false, bAutoPlay = false;
    float Elapsed = 0;
    FString InitialSelection;
    FString InitialFrom, InitialTo;
    FString Capture;
    bool bCapturing = false;
    int32 Warmup = 0;
};
