#include "ViewerPanel.h"
#include "ViewerController.h"
#include "ViewerSession.h"
#include "Brushes/SlateRoundedBoxBrush.h"
#include "Engine/GameViewportClient.h"
#include "Engine/World.h"
#include "Rendering/DrawElements.h"
#include "Framework/Application/SlateApplication.h"
#include "Fonts/FontMeasure.h"
#include "Styling/CoreStyle.h"
#include "Widgets/SLeafWidget.h"
#include "Widgets/SViewport.h"
#include "Widgets/Input/SButton.h"
#include "Widgets/Input/SEditableTextBox.h"
#include "Widgets/Layout/SBorder.h"
#include "Widgets/Layout/SBox.h"
#include "Widgets/Layout/SScrollBox.h"
#include "Widgets/SBoxPanel.h"
#include "Widgets/SOverlay.h"
#include "Widgets/Text/STextBlock.h"

namespace
{
const FLinearColor Rail(.012f, .022f, .038f, .986f);
const FLinearColor Bar(.023f, .040f, .066f);
const FLinearColor Ink(.83f, .9f, .98f);
const FLinearColor Muted(.40f, .53f, .67f);
const FLinearColor Mint(.18f, .89f, .76f);
const FLinearColor Gold(1.f, .67f, .22f);

TSharedRef<STextBlock> Label(const FString& Value, int32 Size = 10, FLinearColor Color = Ink,
                             bool bBold = false)
{
    return SNew(STextBlock)
        .Font(FCoreStyle::GetDefaultFontStyle(bBold ? "Bold" : "Regular", Size))
        .ColorAndOpacity(Color).Text(FText::FromString(Value))
        .AutoWrapText(true).WrappingPolicy(ETextWrappingPolicy::AllowPerCharacterWrapping);
}

TSharedRef<SButton> Button(const FString& Text, TFunction<void()> Action, bool bSelected = false)
{
    static const FButtonStyle Style = FButtonStyle()
        .SetNormal(FSlateRoundedBoxBrush(FLinearColor(.035f, .064f, .104f), 5.f))
        .SetHovered(FSlateRoundedBoxBrush(FLinearColor(.058f, .12f, .17f), 5.f))
        .SetPressed(FSlateRoundedBoxBrush(FLinearColor(.01f, .09f, .10f), 5.f));
    static const FButtonStyle Active = FButtonStyle(Style)
        .SetNormal(FSlateRoundedBoxBrush(FLinearColor(.016f, .143f, .15f), 5.f));
    return SNew(SButton).ButtonStyle(bSelected ? &Active : &Style)
        .ContentPadding(FMargin(10, 6)).IsFocusable(false)
        .OnClicked_Lambda([Action = MoveTemp(Action)] { Action(); return FReply::Handled(); })
        [Label(Text, 10, bSelected ? Mint : Ink, bSelected)];
}

TSharedRef<SBorder> Surface(FLinearColor Color, FMargin Padding)
{
    return SNew(SBorder).BorderImage(FCoreStyle::Get().GetBrush("WhiteBrush"))
        .BorderBackgroundColor(Color).Padding(Padding);
}

class SOrbitSurface final : public SCompoundWidget
{
public:
    SLATE_BEGIN_ARGS(SOrbitSurface) {}
    SLATE_END_ARGS()
    void Construct(const FArguments&, AViewerController* Owner)
    {
        Controller = Owner;
        SetClipping(EWidgetClipping::ClipToBounds);
        ForceVolatile(true);
        ChildSlot[SNew(SBox)];
    }
    int32 OnPaint(const FPaintArgs& Args, const FGeometry& Geometry, const FSlateRect& Rect,
                  FSlateWindowElementList& Elements, int32 Layer, const FWidgetStyle& Style, bool bEnabled) const override
    {
        Layer = SCompoundWidget::OnPaint(Args, Geometry, Rect, Elements, Layer, Style, bEnabled);
        if (!Controller.IsValid()) return Layer;
        const CT::FSession* Session = Controller->Session();
        if (!Session || !Session->Scene.Illustrative()) return Layer;
        auto* View = Controller->GetWorld()->GetGameViewport();
        if (!View || !View->GetGameViewportWidget()) return Layer;
        FVector2D Pixels;
        View->GetViewportSize(Pixels);
        if (Pixels.X <= 0 || Pixels.Y <= 0) return Layer;
        const FGeometry& Full = View->GetGameViewportWidget()->GetCachedGeometry();
        const auto Font = FCoreStyle::GetDefaultFontStyle("Bold", 10);
        const auto Measure = FSlateApplication::Get().GetRenderer()->GetFontMeasureService();
        static const FSlateRoundedBoxBrush Badge(FLinearColor::White, 4.f);
        TArray<FBox2D> Occupied;
        for (const auto& P : Session->Scene.Parts)
        {
            FVector2D Pixel;
            const bool bSelected = P.Id == Session->Selected;
            if (!Controller->ProjectWorldLocationToScreen(P.Center + FVector(0,0,P.Size.Z*.5), Pixel)) continue;
            const FVector2D Point = Geometry.AbsoluteToLocal(Full.LocalToAbsolute(Pixel / Pixels * Full.GetLocalSize()));
            const FVector2D Extent = Measure->Measure(P.Caption, Font) * .5 + FVector2D(7,4);
            const FBox2D Area(Point - Extent, Point + Extent);
            if (!bSelected && Occupied.ContainsByPredicate([&](const FBox2D& B) { return Area.Intersect(B); })) continue;
            Occupied.Add(Area);
            const int32 Z = Layer + (bSelected ? 3 : 1);
            const auto Box = Geometry.ToPaintGeometry(FVector2f(Extent * 2), FSlateLayoutTransform(FVector2f(Area.Min)));
            FSlateDrawElement::MakeBox(Elements, Z, Box, &Badge, ESlateDrawEffect::None, bSelected ? Mint : Rail);
            const auto Text = Geometry.ToPaintGeometry(FVector2f(Extent * 2),
                FSlateLayoutTransform(FVector2f(Area.Min + FVector2D(7,4))));
            FSlateDrawElement::MakeText(Elements, Z+1, Text, P.Caption, Font, ESlateDrawEffect::None, bSelected ? Rail : Ink);
        }
        return Layer + 4;
    }
    FReply OnMouseButtonDown(const FGeometry&, const FPointerEvent& Event) override
    {
        const FKey Key = Event.GetEffectingButton();
        if (Key != EKeys::LeftMouseButton && Key != EKeys::MiddleMouseButton) return FReply::Unhandled();
        Start = Event.GetScreenSpacePosition();
        bPan = Event.IsShiftDown() || Key == EKeys::MiddleMouseButton;
        bDrag = false;
        return FReply::Handled().CaptureMouse(AsShared()).SetUserFocus(AsShared());
    }
    FReply OnMouseMove(const FGeometry&, const FPointerEvent& Event) override
    {
        if (!HasMouseCapture() || !Controller.IsValid()) return FReply::Unhandled();
        if (FVector2D::Distance(Start, Event.GetScreenSpacePosition()) > 3) bDrag = true;
        if (bDrag) Controller->Orbit(Event.GetCursorDelta(), bPan);
        return FReply::Handled();
    }
    FReply OnMouseButtonUp(const FGeometry&, const FPointerEvent& Event) override
    {
        if (!HasMouseCapture()) return FReply::Unhandled();
        if (!bDrag && !bPan) Pick(Event, false);
        return FReply::Handled().ReleaseMouseCapture();
    }
    FReply OnMouseButtonDoubleClick(const FGeometry&, const FPointerEvent& Event) override
    {
        Pick(Event, true);
        return FReply::Handled();
    }
    FReply OnMouseWheel(const FGeometry&, const FPointerEvent& Event) override
    {
        if (Controller.IsValid()) Controller->Zoom(Event.GetWheelDelta());
        return FReply::Handled();
    }
    bool SupportsKeyboardFocus() const override { return true; }
private:
    void Pick(const FPointerEvent& Event, bool bFocus)
    {
        if (!Controller.IsValid()) return;
        UGameViewportClient* View = Controller->GetWorld()->GetGameViewport();
        if (!View || !View->GetGameViewportWidget()) return;
        const FGeometry& Geometry = View->GetGameViewportWidget()->GetCachedGeometry();
        const FVector2D Size = Geometry.GetLocalSize();
        if (Size.X <= 0 || Size.Y <= 0) return;
        FVector2D Pixels;
        View->GetViewportSize(Pixels);
        const FVector2D Local = Geometry.AbsoluteToLocal(Event.GetScreenSpacePosition());
        Controller->PickAt(Local * Pixels / Size, bFocus);
    }
    TWeakObjectPtr<AViewerController> Controller;
    FVector2D Start;
    bool bPan = false, bDrag = false;
};

// A logical marker can move without drawing a fictitious physical cable.
class SHopStrip final : public SLeafWidget
{
public:
    SLATE_BEGIN_ARGS(SHopStrip) {}
    SLATE_END_ARGS()
    void Construct(const FArguments&, AViewerController* Owner, int32 Count, int32 Active)
    {
        Controller = Owner;
        Hops = Count;
        Index = Active;
        ForceVolatile(true);
    }
    FVector2D ComputeDesiredSize(float) const override { return FVector2D(120, 17); }
    int32 OnPaint(const FPaintArgs&, const FGeometry& Geometry, const FSlateRect&,
                  FSlateWindowElementList& Elements, int32 Layer, const FWidgetStyle&, bool) const override
    {
        static const FSlateRoundedBoxBrush Brush(FLinearColor::White, 5.f);
        const float Width = FMath::Max(1.f, float(Geometry.GetLocalSize().X) - 12);
        auto Draw = [&](float X, float W, float H, FLinearColor Color)
        {
            const auto Box = Geometry.ToPaintGeometry(FVector2f(W, H),
                FSlateLayoutTransform(FVector2f(6 + X, (17 - H) / 2)));
            FSlateDrawElement::MakeBox(Elements, Layer, Box, &Brush, ESlateDrawEffect::None, Color);
        };
        Draw(0, Width, 2, Muted);
        if (Index >= 0 && Controller.IsValid())
        {
            const float X = Width * (Index + Controller->HopFraction()) / Hops;
            Draw(0, X, 2, Mint);
            Draw(X - 5, 10, 10, Gold);
        }
        if (Width / Hops > 6)
            for (int32 I = 0; I <= Hops; ++I) Draw(Width * I / Hops - 2, 4, 4, Ink);
        return Layer;
    }
private:
    TWeakObjectPtr<AViewerController> Controller;
    int32 Hops = 1, Index = INDEX_NONE;
};
}

void SViewerPanel::Construct(const FArguments&, AViewerController* InController,
                             TSharedPtr<CT::FSession> InModel)
{
    Controller = InController;
    Model = InModel;
    Count = Label({}, 10, Muted);
    Status = Label({}, 11, Gold);
    TSharedRef<SBorder> Header = Surface(Bar, FMargin(18, 11));
    Header->SetContent(
        SNew(SHorizontalBox)
        + SHorizontalBox::Slot().AutoWidth().VAlign(VAlign_Center)[Label(TEXT("CompuTwin"), 15, Mint, true)]
        + SHorizontalBox::Slot().AutoWidth().Padding(20, 0, 6, 0)[Button(TEXT("Back"), [this] { Model->Back(); })]
        + SHorizontalBox::Slot().AutoWidth()[Button(TEXT("Root"), [this] { Model->Open({}); })]
        + SHorizontalBox::Slot().FillWidth(1).Padding(10, 0).VAlign(VAlign_Center)
            [SNew(SScrollBox).Orientation(Orient_Horizontal).ScrollBarVisibility(EVisibility::Collapsed)
             + SScrollBox::Slot()[SAssignNew(Breadcrumbs, SHorizontalBox)]]
        + SHorizontalBox::Slot().AutoWidth().Padding(4, 0)[Button(TEXT("Frame all"), [this] { Controller->Home(); })]
        + SHorizontalBox::Slot().AutoWidth()[Button(TEXT("Reload"), [this] { Model->Open(Model->Here, false); })]
    );
    TSharedRef<SBorder> Left = Surface(Rail, FMargin(14, 16));
    Left->SetContent(
        SNew(SVerticalBox)
        + SVerticalBox::Slot().AutoHeight()[Label(TEXT("Explorer"), 14, Ink, true)]
        + SVerticalBox::Slot().AutoHeight().Padding(0, 5, 0, 12)[Count.ToSharedRef()]
        + SVerticalBox::Slot().AutoHeight().Padding(0, 0, 0, 10)
        [
            SAssignNew(Search, SEditableTextBox).HintText(FText::FromString(TEXT("Filter this page")))
            .Padding(FMargin(8, 7))
            .OnTextChanged_Lambda([this](const FText& Value) { Filter = Value.ToString(); Explorer(); })
        ]
        + SVerticalBox::Slot().FillHeight(1)[SAssignNew(Tree, SScrollBox)]
    );
    TSharedRef<SBorder> Right = Surface(Rail, FMargin(16, 16));
    Right->SetContent(
        SNew(SVerticalBox)
        + SVerticalBox::Slot().AutoHeight().Padding(0, 0, 0, 10)[Label(TEXT("Inspector"), 14, Ink, true)]
        + SVerticalBox::Slot().FillHeight(1)[SAssignNew(Details, SScrollBox)]
        + SVerticalBox::Slot().AutoHeight().Padding(0, 12, 0, 0)
          [SAssignNew(TraceBox, SBox).MaxDesiredHeight(388)[SAssignNew(Hops, SScrollBox)]]
    );
    TSharedRef<SBorder> Footer = Surface(Bar, FMargin(18, 9));
    Footer->SetContent(Label(TEXT("Double-click to open     /     F to focus     /     Backspace to return     /     Drag to orbit     /     Shift + drag to pan     /     Scroll to zoom"), 10, Muted));
    ChildSlot
    [
        SNew(SVerticalBox)
        + SVerticalBox::Slot().AutoHeight()[Header]
        + SVerticalBox::Slot().FillHeight(1)
        [
            SNew(SHorizontalBox)
            + SHorizontalBox::Slot().AutoWidth()[SNew(SBox).WidthOverride(266)[Left]]
            + SHorizontalBox::Slot().FillWidth(1)
            [
                SNew(SOverlay)
                + SOverlay::Slot()[SNew(SOrbitSurface, InController)]
                + SOverlay::Slot().VAlign(VAlign_Top).Padding(16)[Status.ToSharedRef()]
            ]
            + SHorizontalBox::Slot().AutoWidth()[SNew(SBox).WidthOverride(300)[Right]]
        ]
        + SVerticalBox::Slot().AutoHeight()[Footer]
    ];
}

void SViewerPanel::Refresh(bool bNewScene)
{
    const CT::FPage& Page = Model->Scene;
    if (bNewScene)
    {
        if (LastScope != Model->Here.Scope) Search->SetText(FText::GetEmpty());
        LastScope = Model->Here.Scope;
        Breadcrumbs->ClearChildren();
        if (Page.Crumbs.IsEmpty())
            Breadcrumbs->AddSlot().AutoWidth()[Label(LastScope.IsEmpty() ? TEXT("System") : LastScope, 11)];
        for (int32 I = 0; I < Page.Crumbs.Num(); ++I)
        {
            const auto& Level = Page.Crumbs[I];
            Breadcrumbs->AddSlot().AutoWidth().Padding(5,0).VAlign(VAlign_Center)[Label(TEXT("›"), 12, Muted)];
            Breadcrumbs->AddSlot().AutoWidth()[Button(Page.CrumbCaption(I),
                [this, Id = Level.Id] { if (Id != Model->Here.Scope) Model->Open({Id, 0, {}}); },
                Level.Id == LastScope)];
        }
    }
    int32 Diagrams = 0, Unplaced = 0;
    for (const CT::FPart& Part : Page.Parts)
    {
        Diagrams += Part.PositionKind == TEXT("diagram");
        Unplaced += !Part.Placed();
    }
    FString Counts = FString::Printf(TEXT("%d visible   /   %d unplaced"), Page.Parts.Num() - Unplaced, Unplaced);
    if (Page.Illustrative())
    {
        Counts = FString::Printf(TEXT("%d %s"), Page.Parts.Num(), Page.Parts.Num() == 1 ? TEXT("part") : TEXT("parts"));
        if (Page.Wires.Num()) Counts += FString::Printf(TEXT("   /   %d %s shown"), Page.Wires.Num(),
            Page.Wires.Num() == 1 ? TEXT("link") : TEXT("links"));
    }
    if (!Page.Instances.IsEmpty() && Page.Instances != TEXT("0"))
        Counts += TEXT("\n") + Page.Instances + (Page.Instances == TEXT("1") ? TEXT(" instance in scope") : TEXT(" instances in scope"));
    Count->SetText(FText::FromString(Counts));
    FString Message = Model->Status;
    bool bOverview = false;
    if (Message.IsEmpty() && Page.bFoldedDiagram)
        Message = TEXT("Expanded rack diagram   ·   Equipment arranged in columns");
    if (Message.IsEmpty() && Page.bIsolated)
        Message = Page.Illustrative() ? TEXT("Isolated part   ·   Illustrative layout") : TEXT("Isolated part");
    if (Message.IsEmpty() && Page.Interior && Page.Interior->TryGetBoolField(TEXT("rack_overview"), bOverview) && bOverview)
        Message = TEXT("Cabinet overview   ·   Open a row or rack for equipment");
    if (Message.IsEmpty() && Page.bInventory)
        Message = TEXT("Unplaced inventory   ·   Illustrative layout");
    if (Message.IsEmpty() && Page.Illustrative())
        Message = TEXT("Illustrative layout   ·   Not to scale");
    if (Message.IsEmpty() && Diagrams) Message = TEXT("Diagram placement");
    if (Message.IsEmpty() && Unplaced == Page.Parts.Num())
        Message = TEXT("No positioned hardware here. Inspect an item or open a child scope.");
    Status->SetText(FText::FromString(Message));
    if (bNewScene || LastSelection != Model->Selected) Explorer();
    if (bNewScene) Tree->ScrollToStart();
    if (LastSelection != Model->Selected) Details->ScrollToStart();
    LastSelection = Model->Selected;
    Inspector();
    TracePanel();
}

void SViewerPanel::Explorer()
{
    Tree->ClearChildren();
    auto Add = [this](TSharedRef<SWidget> Widget) { Tree->AddSlot().Padding(0, 2)[Widget]; };
    const CT::FPage& Page = Model->Scene;
    const CT::FLocation& Here = Model->Here;
    if (Page.Children > CT::Window)
    {
        Add(Label(FString::Printf(TEXT("Children %lld – %lld of %lld"), Here.Offset + 1,
            FMath::Min(Here.Offset + CT::Window, Page.Children), Page.Children), 10, Muted));
        if (Here.Offset > 0)
            Add(Button(TEXT("Previous children"), [this] {
                Model->Open({Model->Here.Scope, Model->Here.Offset - CT::Window, Model->Here.Cursor});
            }));
        if (Here.Offset + CT::Window < Page.Children)
            Add(Button(TEXT("Next children"), [this] {
                Model->Open({Model->Here.Scope, Model->Here.Offset + CT::Window, Model->Here.Cursor});
            }));
    }
    if (!Page.Next.IsEmpty()) Add(Button(TEXT("Next records"), [this] {
        Model->Open({Model->Here.Scope, Model->Here.Offset, Model->Scene.Next});
    }));
    bool bPlaced = false, bUnplaced = false, bBranch = false;
    // Show rows and other direct children before a potentially long list
    // of cabinets owned by this scope. Keep the complete address on hover.
    for (const CT::FBranch& Branch : Page.Branches)
    {
        if (Model->Find(Branch.Id)) continue;
        const FString Caption = Branch.Caption(Here.Scope);
        if (!Filter.IsEmpty() && !Branch.Id.Contains(Filter) && !Caption.Contains(Filter)) continue;
        if (!bBranch) Add(Label(TEXT("CHILD SCOPES"), 9, Muted, true));
        bBranch = true;
        auto Open = Button(Caption + TEXT("  ›"), [this, Id = Branch.Id] { Model->Enter(Id); });
        Open->SetToolTipText(FText::FromString(Branch.Id));
        Add(Open);
    }
    for (const CT::FPart& Part : Page.Parts)
    {
        if (!Filter.IsEmpty() && !Part.Id.Contains(Filter) && !Part.Role.Contains(Filter)
            && !Part.Name.Contains(Filter)) continue;
        bool& bStarted = Part.Placed() ? bPlaced : bUnplaced;
        if (!bStarted)
        {
            Add(Label(Part.Placed() ? TEXT("IN VIEW") : TEXT("UNPLACED"), 9, Muted, true));
            bStarted = true;
        }
        auto Row = SNew(SHorizontalBox)
            + SHorizontalBox::Slot().FillWidth(1)[Button(Part.Symbol() ? Part.Caption : Part.Id,
                [this, Id = Part.Id] { Model->Select(Id); }, Part.Id == Model->Selected)];
        if (Model->CanEnter(Part.Id))
            Row->AddSlot().AutoWidth().Padding(3,0,0,0)[Button(TEXT("›"), [this, Id = Part.Id] { Model->Enter(Id); })];
        Add(Row);
    }
    if (!bPlaced && !bUnplaced && !bBranch && !Model->bLoading)
        Add(Label(Filter.IsEmpty() ? TEXT("No children on this page.") : TEXT("No matches on this page."), 10, Muted));
}

void SViewerPanel::Inspector()
{
    Details->ClearChildren();
    auto Add = [this](TSharedRef<SWidget> Widget) { Details->AddSlot().Padding(0, 3)[Widget]; };
    const CT::FPart* Part = Model->Find(Model->Selected);
    if (Model->Scene.bIsolated)
        Add(Button(TEXT("Return to assembly"), [this] { Model->Back(); }));
    else if (Part)
        Add(Button(TEXT("Isolate"), [this] { Model->Isolate(Model->Selected); }));
    if (Model->Scene.Illustrative() && !Model->Scene.bInventory)
    {
        const auto& Page = Model->Scene;
        if (!Part)
        {
            Add(Label(Page.Crumbs.IsEmpty() ? TEXT("Assembly") :
                Page.CrumbCaption(Page.Crumbs.Num() - 1), 14, Ink, true));
            Add(Label(Model->Here.Scope, 10, Muted));
            Add(Label(TEXT("Click a part to inspect it. Double-click to open it, or choose › in Explorer."), 11));
            if (Page.Wires.Num()) Add(Label(TEXT("Lines show modeled connections. Their routes are illustrative."), 10, Gold));
            for (const auto& Wire : Page.Wires)
            {
                const auto* A = Model->Find(Wire.A);
                const auto* B = Model->Find(Wire.B);
                if (A && B) Add(Label(A->Caption + TEXT("  ·  ") + B->Caption + TEXT("   /   ") + Wire.Medium, 10, Muted));
            }
        }
        else
        {
            Add(Label(Part->Role.Replace(TEXT("_"), TEXT(" ")).ToUpper(), 9, Mint, true));
            Add(Label(Part->Caption, 14, Ink, true));
            Add(Label(Part->Id, 10, Muted));
            if (Model->CanEnter(Part->Id))
                Add(Button(TEXT("Open inside  ›"), [this] { Model->Enter(Model->Selected); }, true));
            else Add(Label(TEXT("End of modeled hierarchy"), 10, Gold));
            Add(Button(TEXT("Focus"), [this] { Controller->Focus(Model->Selected); }));
            if (!Part->Below.IsEmpty() && Part->Below != TEXT("0"))
                Add(Label(Part->Below + (Part->Below == TEXT("1") ? TEXT(" nested instance") : TEXT(" nested instances")), 10, Mint));
            const auto& Fact = Part->Facts;
            const FString Spec = CT::Text(Fact, TEXT("specification_id"));
            if (!Spec.IsEmpty()) Add(Label(Spec, 10, Muted));
            const FString Bytes = CT::Text(Fact, TEXT("capacity_bytes"));
            if (!Bytes.IsEmpty()) Add(Label(Bytes + TEXT(" bytes"), 10, Ink));
            const FString Cores = CT::Text(Fact, TEXT("core_count"));
            if (!Cores.IsEmpty()) Add(Label(Cores + TEXT(" declared cores"), 10, Ink));
            if (const auto Pose = CT::Object(Fact, TEXT("placement")))
                Add(Label(FString::Printf(TEXT("Board origin  %.4g × %.4g mm  ·  %s"),
                    CT::Number(Pose, TEXT("x_nm"))/1.e6, CT::Number(Pose, TEXT("y_nm"))/1.e6,
                    *CT::Text(Pose, TEXT("side"))), 10, Ink));
            TArray<FString> Names;
            for (const auto& Port : CT::Items(Fact, TEXT("ports"))) Names.Add(Port->AsString());
            if (!Names.IsEmpty())
            {
                Add(Label(TEXT("TERMINALS"), 9, Mint, true));
                Add(Label(FString::Join(Names, TEXT("  ·  ")), 10));
            }
            if (Part->Connections.Num()) Add(Label(TEXT("CONNECTIONS"), 9, Mint, true));
            for (const FString& Link : Part->Connections) Add(Label(Link, 10, Muted));
        }
        bool bTruncated = false;
        if (Page.Interior && Page.Interior->TryGetBoolField(TEXT("truncated"), bTruncated) && bTruncated)
            Add(Label(TEXT("Open a smaller scope for component details."), 10, Gold));
        if (!Page.Interior) Add(Label(TEXT("Rebuild fabric-cli for full breadcrumbs and component facts."), 10, Gold));
        return;
    }
    if (!Part)
    {
        Add(Label(TEXT("Select a rack or device in the scene or Explorer to inspect it."), 11, Muted));
        if (!Model->Scene.Cables.IsEmpty())
            Add(Label(Model->Scene.Cables + TEXT(" cables in scope"), 10, Mint));
        Add(Label(TEXT("To follow a path, select a device and choose From beside a port. Select a second device and choose To."), 10, Muted));
        return;
    }
    Add(Label(Part->Role.ToUpper(), 9, Mint, true));
    Add(Label(Part->Id, 12, Ink, true));
    if (!Model->Detail.IsEmpty() && Model->Detail != Part->Id) Add(Label(Model->Detail, 10, Muted));
    if (Model->Scene.bFoldedDiagram && Part->Kind == TEXT("rack"))
    {
        Add(Label(TEXT("Diagram envelope   ·   Not to scale"), 10, Gold));
        Add(Button(TEXT("Focus"), [this] { Controller->Focus(Model->Selected); }));
    }
    else if (Model->Scene.bInventory)
    {
        Add(Label(TEXT("No physical placement"), 10, Gold));
        Add(Button(TEXT("Focus"), [this] { Controller->Focus(Model->Selected); }));
    }
    else if (Part->Placed())
    {
        Add(Label(FString::Printf(TEXT("%.1f × %.1f × %.1f cm\nWidth × depth × height"),
            Part->Size.Y, Part->Size.X, Part->Size.Z), 10, Muted));
        Add(Label(Part->PositionKind == TEXT("diagram") ? TEXT("Diagram placement") :
                  Part->PositionKind, 10, Part->PositionKind == TEXT("diagram") ? Gold : Mint));
        Add(Button(TEXT("Focus"), [this] { Controller->Focus(Model->Selected); }));
    }
    else Add(Label(TEXT("No physical placement"), 10, Gold));
    if (Model->CanEnter(Part->Id))
        Add(Button(TEXT("Open inside  ›"), [this] { Model->Enter(Model->Selected); }, true));
    if (!Part->Rack.IsEmpty()) Add(Label(TEXT("Rack   /   ") + Part->Rack, 10, Muted));
    if (Part->Ports > 0 || !Model->Ports.IsEmpty())
        Add(Label(FString::Printf(TEXT("PORTS   /   %d"), Part->Ports), 9, Muted, true));
    for (const FString& Port : Model->Ports)
    {
        FString Local = Port;
        Local.RemoveFromStart(Part->Id + TEXT("/"), ESearchCase::CaseSensitive);
        Add(SNew(SHorizontalBox)
            + SHorizontalBox::Slot().FillWidth(1).VAlign(VAlign_Center)[Label(Local)]
            + SHorizontalBox::Slot().AutoWidth().Padding(3, 0)[Button(TEXT("From"), [this, Port] {
                Model->Trace(Port, Model->To);
            }, Port == Model->From)]
            + SHorizontalBox::Slot().AutoWidth()[Button(TEXT("To"), [this, Port] {
                Model->Trace(Model->From, Port);
            }, Port == Model->To)]);
    }
}

void SViewerPanel::TracePanel()
{
    Hops->ClearChildren();
    const bool bPath = !Model->From.IsEmpty() || !Model->To.IsEmpty();
    TraceBox->SetVisibility(bPath ? EVisibility::Visible : EVisibility::Collapsed);
    if (!bPath) return;
    auto Add = [this](TSharedRef<SWidget> Widget) { Hops->AddSlot().Padding(0, 2)[Widget]; };
    Add(SNew(SHorizontalBox)
        + SHorizontalBox::Slot().FillWidth(1).VAlign(VAlign_Center)[Label(TEXT("Path"), 13, Ink, true)]
        + SHorizontalBox::Slot().AutoWidth()[Button(TEXT("Clear"), [this] { Model->ClearPath(); })]);
    if (!Model->From.IsEmpty()) Add(Label(TEXT("From   ") + Model->From, 10, Muted));
    if (!Model->To.IsEmpty()) Add(Label(TEXT("To       ") + Model->To, 10, Muted));
    Add(Label(Model->PathStatus, 10, Mint));
    if (Model->Path.Hops.IsEmpty()) return;
    Add(Button(Controller->Playing() ? TEXT("Pause") : TEXT("Play logical hops"), [this] {
        Controller->Play(!Controller->Playing());
    }, Controller->Playing()));
    Add(SNew(SHopStrip, Controller.Get(), Model->Path.Hops.Num(), Model->ActiveHop));
    Add(Label(TEXT("Illustrative steps · no measured timing"), 9, Muted));
    for (int32 I = 0; I < Model->Path.Hops.Num(); ++I)
    {
        const CT::FHop& Hop = Model->Path.Hops[I];
        Add(Button(FString::Printf(TEXT("%d   %s\n%s"), I + 1, *Hop.Relation, *Hop.To),
            [this, I] { Controller->Play(false, I); }, I == Model->ActiveHop));
    }
}
