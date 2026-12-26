import { useEffect } from 'react';

export const holdsFiles = (event: { dataTransfer: DataTransfer | null }) => !!event.dataTransfer?.types.includes('Files');

/** Keeps the app open when someone drops a file where nothing takes it. The
 * browser would show the file in its place, and that ends a call. */
export function useStrayFiles() {
  useEffect(() => {
    const keep = (event: DragEvent) => {
      if (!holdsFiles(event) || event.defaultPrevented) return;
      event.preventDefault();
      event.dataTransfer!.dropEffect = 'none';
    };
    window.addEventListener('dragover', keep);
    window.addEventListener('drop', keep);
    return () => {
      window.removeEventListener('dragover', keep);
      window.removeEventListener('drop', keep);
    };
  }, []);
}
