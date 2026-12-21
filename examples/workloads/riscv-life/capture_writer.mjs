/** Publish a capture without constructing a string spanning its top-level arrays. */
import { open, unlink } from 'node:fs/promises';

// A property wrapper preserves JSON's toJSON(key), omission and escaping rules.
function propertyJson(key, value) {
  const encodedKey = JSON.stringify(key);
  const encoded = JSON.stringify({ [key]: value });
  return encoded === '{}' ? undefined : encoded.slice(encodedKey.length + 2, -1);
}

export async function writeCapture(output, capture) {
  // Opening outside cleanup prevents an EEXIST failure from removing caller data.
  const file = await open(output, 'wx');
  try {
    let pending = '';
    async function write(chunk) {
      pending += chunk;
      if (pending.length >= 64 * 1024) {
        await file.writeFile(pending);
        pending = '';
      }
    }
    await write('{');
    let separator = '';
    for (const key of Object.keys(capture)) {
      const value = capture[key];
      if (Array.isArray(value)) {
        await write(`${separator}${JSON.stringify(key)}:[`);
        // Match native JSON array traversal, including holes and toJSON keys.
        const length = value.length;
        for (let index = 0; index < length; index++) {
          await write(`${index ? ',' : ''}${propertyJson(String(index), value[index]) ?? 'null'}`);
        }
        await write(']');
      } else {
        const encoded = propertyJson(key, value);
        if (encoded === undefined) continue;
        await write(`${separator}${JSON.stringify(key)}:${encoded}`);
      }
      separator = ',';
    }
    await write('}');
    if (pending) await file.writeFile(pending);
    await file.close();
  } catch (error) {
    // The handle and path were created by this invocation, including on a
    // serialization error after earlier chunks have already reached the file.
    await file.close().catch(() => {});
    await unlink(output).catch(cleanupError => {
      if (cleanupError.code !== 'ENOENT') {
        throw new AggregateError([error, cleanupError], 'Capture publication and cleanup failed');
      }
    });
    throw error;
  }
}
