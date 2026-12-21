import { extractPython } from '@memdev/python-adapter';
import type { SourceExtractor } from '../requests/sourcePublication.js';

/** Adapter entry point; exact text is supplied by the existing capture workflow. */
export const extractSourceAnnotations: SourceExtractor = async ({ source, text }, signal) => {
  if (source.language !== 'python') return { source, extraction: { state: 'unavailable', reason: 'language_adapter_unavailable' }, scopes: [], declarations: [], diagnostics: [] };
  const input = source.buffer_origin === 'editor'
    ? { uri: source.uri, text, buffer_origin: 'editor' as const, document_version: source.document_version! }
    : { uri: source.uri, text, buffer_origin: 'disk' as const, document_version: null };
  return extractPython(input, signal);
};
