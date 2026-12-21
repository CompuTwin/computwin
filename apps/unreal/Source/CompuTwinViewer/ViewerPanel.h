#pragma once

#include "CoreMinimal.h"
#include "Widgets/SCompoundWidget.h"

namespace CT { class FSession; }
class AViewerController;
class SBox;
class SScrollBox;
class STextBlock;
class SHorizontalBox;
class SEditableTextBox;

class SViewerPanel final : public SCompoundWidget
{
public:
    SLATE_BEGIN_ARGS(SViewerPanel) {}
    SLATE_END_ARGS()

    void Construct(const FArguments& Args, AViewerController* InController,
                   TSharedPtr<CT::FSession> InModel);
    void Refresh(bool bNewScene);

private:
    void Explorer();
    void Inspector();
    void TracePanel();

    TWeakObjectPtr<AViewerController> Controller;
    TSharedPtr<CT::FSession> Model;
    TSharedPtr<SScrollBox> Tree, Details, Hops;
    TSharedPtr<STextBlock> Count, Status;
    TSharedPtr<SHorizontalBox> Breadcrumbs;
    TSharedPtr<SEditableTextBox> Search;
    TSharedPtr<SBox> TraceBox;
    FString Filter, LastSelection, LastScope;
};
