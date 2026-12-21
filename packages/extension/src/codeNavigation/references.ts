import { machineEntityKey, type MemdevCodeContextResponse } from '@memdev/contracts';
import type { DeepReadonly } from '@memdev/core';
type Context = Extract<DeepReadonly<MemdevCodeContextResponse>, { status: 'ok' }>['context'];
export interface CodeReference { uri: string; start: number; end: number; symbol: string; role: string }

/** Passive current-source index. The owning process refreshes it and handles invalidation. */
export class CodeReferences {
  #sources = new Map<string, { workspace: string; profile: string; entries: Map<string, CodeReference[]> }>();
  update(context: Context): void {
    const entries = new Map<string, CodeReference[]>();
    for (const scope of context.scopes) for (const field of ['target_role','memory_role'] as const) {
      const binding = scope.role_bindings[field];
      if (binding?.state !== 'resolved') continue;
      const ids = scope.field_sources[field] ?? [];
      for (const declaration of scope.declarations) {
        if (!ids.some(id => id === declaration.id) || declaration.origin.kind !== 'annotation' || !declaration.origin.location.span) continue;
        const location = declaration.origin.location, key = machineEntityKey(binding.entity);
        const value = { uri: location.uri, start: location.span!.start, end: location.span!.end,
          symbol: scope.scope.kind === 'file' ? '' : scope.scope.symbol, role: binding.role };
        const list = entries.get(key) ?? [];
        if (!list.some(item => item.uri === value.uri && item.start === value.start && item.end === value.end)) list.push(value);
        entries.set(key,list);
      }
    }
    this.#sources.set(context.source.uri, { workspace: context.workspace_uri, profile: context.profile, entries });
  }
  forEntity(workspace: string, profile: string, key: string): CodeReference[] {
    return [...this.#sources.values()].filter(source => source.workspace === workspace && source.profile === profile)
      .flatMap(source => source.entries.get(key) ?? []);
  }
  invalidate(workspace: string): void { for (const [uri, source] of this.#sources) if (source.workspace === workspace) this.#sources.delete(uri); }
  clear(): void { this.#sources.clear(); }
}
