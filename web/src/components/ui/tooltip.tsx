import {
  cloneElement, useCallback, useEffect, useLayoutEffect, useReducer, useRef,
  type ReactElement, type ReactNode, type Ref,
} from 'react';

import { anchorPopup } from './anchor-popup';
import { isQuietFocus } from './focus';
import { Keys } from './keys';
import { onLongPress } from './long-press';
import type { Side } from './place-popup';
import { HIDDEN, hintTransition } from './tooltip-machine';

const WAIT_MS = 450;
/** Long enough to cross the gap between the control and its hint. */
const LEAVE_MS = 120;
/** Moving along a row of controls shows each hint at once. */
const WARM_MS = 400;

let lastShown = -Infinity;

interface TooltipProps {
  /** Repeats the control's accessible name for people who only see an icon. */
  label: ReactNode;
  /** Keys that do the same, such as "Ctrl F". */
  shortcut?: string;
  /** One sentence more under the name. The control says it with `aria-description`. */
  note?: string;
  side?: Side;
  /** Keeps the hint away, for example while the control's own menu is open. */
  off?: boolean;
  /** Only when there is no room for the text of the control and it ends in "…". */
  whenCut?: boolean;
  /** A finger that rests on the control shows it too. */
  hold?: boolean;
  /** One control that passes `ref` to its element. */
  children: ReactElement<{ ref?: Ref<HTMLElement> }>;
}

/** A control that ignores presses. A busy one takes them again in a moment. */
const OFF = '[aria-disabled="true"]:not([aria-busy="true"])';

/**
 * A hint beside a control, on hover or keyboard focus. A tap shows it only on a control that is off,
 * where nothing else happens. So it must not be the only place that says something: the control's
 * accessible name is already this text.
 */
export function Tooltip({
  label, shortcut, note, side = 'top', off = false, whenCut = false, hold = false, children,
}: TooltipProps) {
  const [hint, dispatch] = useReducer(hintTransition, HIDDEN);
  const anchor = useRef<HTMLElement | null>(null);
  const given = children.props.ref;

  const attach = useCallback((node: HTMLElement | null) => {
    if (!node) return;
    anchor.current = node;
    const detach = passRef(given, node);
    const abort = new AbortController();
    const on = (types: string[], listener: (event: Event) => void) => {
      for (const type of types) node.addEventListener(type, listener, { signal: abort.signal });
    };
    const wanted = () => !whenCut || isCut(node);
    let finger = false;
    on(['pointerenter'], (event) => {
      if ((event as PointerEvent).pointerType === 'touch' || !wanted()) return;
      // A control can also come to a pointer that rests, and then nobody asked what it is.
      node.addEventListener('pointermove', () => {
        const warm = performance.now() - lastShown < WARM_MS;
        dispatch({ kind: 'enter', ticket: Symbol(), warm });
      }, { once: true, signal: abort.signal });
    });
    on(['pointerleave'], () => dispatch({ kind: 'leave', ticket: Symbol() }));
    on(['focus'], () => {
      if (node.matches(':focus-visible') && !isQuietFocus() && wanted()) dispatch({ kind: 'focus' });
    });
    on(['blur'], () => dispatch({ kind: 'blur' }));
    on(['pointerdown'], (event) => {
      finger = (event as PointerEvent).pointerType === 'touch';
      dispatch({ kind: 'dismiss' });
    });
    on(['click'], () => dispatch({ kind: finger && node.matches(OFF) && wanted() ? 'hold' : 'dismiss' }));
    if (hold) onLongPress(node, () => dispatch({ kind: 'hold' }), abort.signal);
    return () => {
      abort.abort();
      detach();
      anchor.current = null;
    };
  }, [given, hold, whenCut]);

  useEffect(() => {
    if (hint.kind !== 'waiting' && hint.kind !== 'leaving') return;
    const { ticket } = hint;
    const wait = hint.kind === 'waiting' ? WAIT_MS : LEAVE_MS;
    const timer = window.setTimeout(() => dispatch({ kind: 'due', ticket }), wait);
    return () => window.clearTimeout(timer);
  }, [hint]);

  const visible = !off && (hint.kind === 'shown' || hint.kind === 'leaving');
  return (
    <>
      {cloneElement(children, { ref: attach })}
      {visible && (
        <Bubble
          anchor={anchor}
          side={side}
          onEnter={() => dispatch({ kind: 'enter', ticket: Symbol(), warm: true })}
          onLeave={() => dispatch({ kind: 'leave', ticket: Symbol() })}
          onDismiss={() => dispatch({ kind: 'dismiss' })}
        >
          {label}
          {shortcut && <Keys shortcut={shortcut} />}
          {note && <span className="ui-tooltip__note">{note}</span>}
        </Bubble>
      )}
    </>
  );
}

interface BubbleProps {
  anchor: { readonly current: HTMLElement | null };
  side: Side;
  onEnter: () => void;
  onLeave: () => void;
  onDismiss: () => void;
  children: ReactNode;
}

function Bubble({ anchor, side, onEnter, onLeave, onDismiss, children }: BubbleProps) {
  const bubble = useRef<HTMLDivElement>(null);
  const dismiss = useRef(onDismiss);
  dismiss.current = onDismiss;

  useLayoutEffect(() => {
    if (!anchor.current) return;
    const lost = () => dismiss.current();
    const release = anchorPopup(
      bubble.current!, anchor.current, null, { side, align: 'center', gap: 6 }, lost,
    );
    const escape = (event: KeyboardEvent) => { if (event.key === 'Escape') dismiss.current(); };
    const press = (event: PointerEvent) => { if (!bubble.current?.contains(event.target as Node)) dismiss.current(); };
    document.addEventListener('keydown', escape, true);
    document.addEventListener('pointerdown', press, true);
    return () => {
      lastShown = performance.now();
      document.removeEventListener('keydown', escape, true);
      document.removeEventListener('pointerdown', press, true);
      release();
    };
  }, [anchor, side]);

  return (
    <div
      ref={bubble}
      role="tooltip"
      popover="manual"
      className="ui-layer ui-tooltip"
      onPointerEnter={onEnter}
      onPointerMove={(event) => { if (event.pointerType !== 'touch' && covers(event)) onDismiss(); }}
      onPointerLeave={onLeave}
    >
      {children}
    </div>
  );
}

/** Whether the hint lies over a control here, which is what someone goes to. */
function covers({ clientX, clientY, currentTarget }: { clientX: number; clientY: number; currentTarget: Element }): boolean {
  return document.elementsFromPoint(clientX, clientY)
    .some((part) => !currentTarget.contains(part) && part.matches('button, a, input, textarea'));
}

/** Whether the element, or a part of it, holds more text than it shows. */
function isCut(node: HTMLElement): boolean {
  return [node, ...node.querySelectorAll<HTMLElement>('*')].some((part) => part.scrollWidth > part.clientWidth);
}

/** Hands an element to a ref of either kind, and returns what takes it back. */
function passRef(ref: Ref<HTMLElement> | undefined, node: HTMLElement): () => void {
  if (typeof ref === 'function') {
    const cleanup = ref(node);
    return typeof cleanup === 'function' ? cleanup : () => { ref(null); };
  }
  if (!ref) return () => {};
  ref.current = node;
  return () => { ref.current = null; };
}
