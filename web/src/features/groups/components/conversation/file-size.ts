/** The size of a file in the unit people know from their own files. */
export function fileSize(bytes: number) {
  return bytes < 1024 * 1024 ? Math.max(1, Math.round(bytes / 1024)) + ' KB' : (bytes / 1024 / 1024).toFixed(1) + ' MB';
}

/** How large a shared file is, and how long the server keeps it. */
export function fileFacts({ size, expiresAt }: { size: number; expiresAt: number }) {
  const expires = new Date(expiresAt * 1000);
  return fileSize(size) + (Number.isFinite(expires.getTime()) ? ', until ' + expires.toLocaleString(undefined, { month: 'long', day: 'numeric', hour: 'numeric', minute: '2-digit' }) : '');
}
