import { useState, type DragEvent } from 'react';
import { holdsFiles } from '@/hooks/use-stray-files';

/** Takes a file that someone drags from another window. Spread `target` on the
 * place for it, and say there what will happen while there are files `over` it.
 * A message has one file, so the first of several counts. Without `onDrop`
 * nothing can be dropped. */
export function useFileDrop(onDrop?: (file: File) => void) {
  const [over, setOver] = useState(0);
  const enter = (event: DragEvent) => {
    if (!onDrop || !holdsFiles(event)) return;
    event.preventDefault();
    event.dataTransfer.dropEffect = 'copy';
    setOver(event.dataTransfer.items?.length || 1);
  };
  return {
    over: onDrop ? over : 0,
    target: {
      onDragEnter: enter, onDragOver: enter,
      onDragLeave: (event: DragEvent) => { if (!event.currentTarget.contains(event.relatedTarget as Node | null)) setOver(0); },
      onDrop: (event: DragEvent) => {
        setOver(0);
        if (!onDrop || !holdsFiles(event)) return;
        event.preventDefault();
        const [file] = event.dataTransfer.files;
        if (file) onDrop(file);
      },
    },
  };
}
