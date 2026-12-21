using UnrealBuildTool;

public class CompuTwinViewerTarget : TargetRules
{
    public CompuTwinViewerTarget(TargetInfo target) : base(target)
    {
        Type = TargetType.Game;
        DefaultBuildSettings = BuildSettingsVersion.V7;
        IncludeOrderVersion = EngineIncludeOrderVersion.Unreal5_8;
        ExtraModuleNames.Add("CompuTwinViewer");
    }
}
