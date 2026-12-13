import { useLayoutEffect, useRef } from 'react';

import { CreateRoomForm } from '@/features/room-creation/components/create-room-form';

export function CreateRoomDialog({
  onClose,
  onCreated,
}: {
  onClose: () => void;
  /** The room was created and the app has moved to it. */
  onCreated: () => void;
}) {
  const ref = useRef<HTMLDialogElement>(null);
  useLayoutEffect(() => {
    const dialog = ref.current;
    dialog?.showModal();
    return () => dialog?.close();
  }, []);

  return (
    <dialog
      ref={ref}
      className="shell-overlay shell-overlay--create"
      aria-label="Create a room"
      onCancel={onClose}
      onClick={(event) => { if (event.target === event.currentTarget) onClose(); }}
    >
      <div className="shell-dialog">
        <div className="shell-dialog__header">
          <span className="shell-dialog__eyebrow">Create a room</span>
          <button type="button" className="shell-dialog__close" aria-label="Close" onClick={onClose}>
            ×
          </button>
        </div>
        <CreateRoomForm onCreated={onCreated} />
      </div>
    </dialog>
  );
}
