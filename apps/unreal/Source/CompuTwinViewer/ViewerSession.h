#pragma once

#include "ViewerModel.h"
#include "Interfaces/IHttpRequest.h"

namespace CT
{
struct FLocation
{
    FString Scope;
    int64 Offset = 0;
    FString Cursor;
    FString Isolated = {};
};

class FSession : public TSharedFromThis<FSession>
{
public:
    explicit FSession(const FString& InApi) : Api(InApi) {}
    virtual ~FSession();

    void Open(FLocation Location, bool bRemember = true, bool bFindOverview = false);
    bool Idle() const { return !bLoading && Active.IsEmpty(); }
    void Back();
    void Enter(const FString& Id);
    void Isolate(const FString& Id);
    bool CanEnter(const FString& Id) const;
    void Select(const FString& Id);
    void Trace(const FString& A, const FString& B);
    void ClearPath();
    const FPart* Find(const FString& Id) const;
    bool CanGoBack() const { return !History.IsEmpty(); }

    FLocation Here;
    FPage Scene;
    FString Status, Selected, Detail, From, To, PathStatus;
    TArray<FString> Ports;
    FTrace Path;
    int32 ActiveHop = INDEX_NONE;
    bool bLoading = false;
    int32 SceneRevision = 0, InfoRevision = 0;

protected:
    using FReply = TFunction<void(FJson, FString)>;
    virtual void Request(const FString& Pathname, FReply Reply, const FString& Payload = {});

private:
    void Cancel();
    void Pump();
    void FinishLayout();
    void Merge(FPage&& Page);
    void InspectPorts(const FPart& Part, const FString& Cursor = {});
    void FetchRoutes(int32 Start);
    struct FJob
    {
        FLocation Location;
        bool bMain = false;
        bool bExpand = false;
    };
    FString Api;
    TArray<FLocation> History;
    TOptional<FPart> Envelope;
    int32 AutoDepth = 0;
    TArray<FHttpRequestPtr> Active;
    TArray<FJob> Queue;
    int32 Running = 0;
    int32 SelectionVersion = 0, PathVersion = 0;
    bool bError = false;
};
}
