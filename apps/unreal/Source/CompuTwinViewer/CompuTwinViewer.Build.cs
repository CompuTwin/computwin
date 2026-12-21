using UnrealBuildTool;

public class CompuTwinViewer : ModuleRules
{
    public CompuTwinViewer(ReadOnlyTargetRules target) : base(target)
    {
        PCHUsage = PCHUsageMode.UseExplicitOrSharedPCHs;
        PrivateDependencyModuleNames.AddRange(new[] {
            "Core", "CoreUObject", "Engine", "InputCore", "HTTP", "Json", "Slate", "SlateCore"
        });
    }
}
