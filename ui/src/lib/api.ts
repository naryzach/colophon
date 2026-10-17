// Transport to the Rust editor backend (same-origin `/api/<command>` JSON calls).

export class ApiError extends Error {}

export async function call<T = unknown>(cmd: string, args: unknown = null): Promise<T> {
  let res: Response;
  try {
    res = await fetch(`/api/${cmd}`, {
      method: 'POST',
      headers: { 'Content-Type': 'application/json' },
      body: JSON.stringify(args),
    });
  } catch {
    throw new ApiError('Cannot reach the Colophon backend. Is `colophon serve` running?');
  }
  const body = await res.json().catch(() => null);
  if (!body || !body.ok) throw new ApiError(body?.error ?? `request failed (${res.status})`);
  return body.data as T;
}

/** Stores a browser `File` as a project asset and returns its asset path. */
export async function upload(file: File): Promise<string> {
  const res = await fetch(`/upload?name=${encodeURIComponent(file.name)}`, { method: 'POST', body: file });
  const body = await res.json().catch(() => null);
  if (!body?.ok) throw new ApiError(body?.error ?? 'upload failed');
  return body.data as string;
}

/** Opens the browser's own file chooser (used when native dialogs are unavailable). */
export function chooseBrowserFiles(accept: string, multiple: boolean): Promise<File[]> {
  return new Promise((resolve) => {
    const input = document.createElement('input');
    input.type = 'file';
    input.accept = accept;
    input.multiple = multiple;
    input.onchange = () => resolve(Array.from(input.files ?? []));
    input.oncancel = () => resolve([]);
    input.click();
  });
}

/** URL of a project asset as served by the backend. */
export function assetUrl(path: string): string {
  return '/assets/' + path.split('/').map(encodeURIComponent).join('/');
}
