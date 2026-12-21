#include "ViewerGameMode.h"
#include "Modules/ModuleManager.h"
#include "ViewerController.h"
#include "GameFramework/Pawn.h"

IMPLEMENT_PRIMARY_GAME_MODULE(FDefaultGameModuleImpl, CompuTwinViewer, "CompuTwinViewer");

AViewerGameMode::AViewerGameMode()
{
    PlayerControllerClass = AViewerController::StaticClass();
    DefaultPawnClass = APawn::StaticClass();
}
