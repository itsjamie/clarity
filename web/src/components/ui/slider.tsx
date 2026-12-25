import { useId, useRef, type CSSProperties, type PointerEvent } from 'react';

import { fingerTransition, UP, type FingerEvent } from './slider-machine';

interface SliderProps {
  label: string;
  /** Leaves the label to screen readers, for a slider beside an icon in a bar. */
  hideLabel?: boolean;
  value: number;
  min?: number;
  max?: number;
  step?: number;
  /** How far an arrow key goes. Without it, as far as one step. */
  keyStep?: number;
  /** How a value reads, such as "120%". Shown beside the label. */
  format?: (value: number) => string;
  onChange: (value: number) => void;
  disabled?: boolean;
  tabIndex?: number;
}

const WAYS: Partial<Record<string, number>> = { ArrowLeft: -1, ArrowDown: -1, ArrowRight: 1, ArrowUp: 1 };

/** Sets an amount, such as a volume. */
export function Slider({
  label, hideLabel = false, value, min = 0, max = 100, step = 1, keyStep = step, format = String, onChange,
  disabled = false, tabIndex,
}: SliderProps) {
  const id = useId();
  const filled = max > min ? (Math.min(max, Math.max(min, value)) - min) / (max - min) : 0;
  const finger = useRef(UP);
  const hear = (event: FingerEvent) => { finger.current = fingerTransition(finger.current, event); };
  const follow = ({ currentTarget, clientX }: PointerEvent<HTMLInputElement>) => {
    // The finger asked for the menu of what the slider is in.
    if (currentTarget.closest('[data-long-press="opened"]')) return;
    const { left, width } = currentTarget.getBoundingClientRect();
    // At both ends the thumb is still inside.
    const thumb = Number.parseFloat(getComputedStyle(currentTarget).getPropertyValue('--thumb')) || 0;
    const share = Math.min(1, Math.max(0, (clientX - left - thumb / 2) / (width - thumb)));
    onChange(Math.min(max, min + Math.round((share * (max - min)) / step) * step));
  };
  return (
    <div className="ui-slider">
      {!hideLabel && (
        <div className="ui-slider__head">
          <label htmlFor={id}>{label}</label>
          <span aria-hidden="true">{format(value)}</span>
        </div>
      )}
      <input
        id={id}
        type="range"
        aria-label={hideLabel ? label : undefined}
        aria-valuetext={format(value)}
        min={min}
        max={max}
        step={step}
        value={value}
        disabled={disabled}
        tabIndex={tabIndex}
        style={{ '--ui-filled': filled } as CSSProperties}
        onPointerDown={({ clientX: x, clientY: y, pointerType }) =>
          hear({ kind: 'down', at: { x, y }, touch: pointerType === 'touch' && !disabled })}
        onPointerMove={(event) => {
          hear({ kind: 'move', at: { x: event.clientX, y: event.clientY } });
          if (finger.current.kind === 'sliding') follow(event);
        }}
        onPointerUp={(event) => {
          if (finger.current.kind === 'resting') follow(event);
          hear({ kind: 'end' });
        }}
        onPointerCancel={() => hear({ kind: 'end' })}
        // The browser would move it as soon as a finger touches it.
        onChange={(event) => { if (finger.current.kind === 'up') onChange(event.currentTarget.valueAsNumber); }}
        onKeyDown={(event) => {
          const way = keyStep === step ? undefined : WAYS[event.key];
          if (!way) return;
          event.preventDefault();
          onChange(Math.min(max, Math.max(min, value + way * keyStep)));
        }}
      />
    </div>
  );
}
