using UnrealBuildTool;

public class CompuTwinViewerEditorTarget : TargetRules
{
    public CompuTwinViewerEditorTarget(TargetInfo target) : base(target)
    {
        Type = TargetType.Editor;
        DefaultBuildSettings = BuildSettingsVersion.V7;
        IncludeOrderVersion = EngineIncludeOrderVersion.Unreal5_8;
        ExtraModuleNames.Add("CompuTwinViewer");
    }
}
