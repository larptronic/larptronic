// Small reusable form widgets so every control shares one themed implementation.
import {
  Children,
  forwardRef,
  isValidElement,
  useEffect,
  useMemo,
  useRef,
  useState,
  type ButtonHTMLAttributes,
  type ChangeEvent,
  type CSSProperties,
  type InputHTMLAttributes,
  type LabelHTMLAttributes,
  type ReactNode,
  type SelectHTMLAttributes,
  type TextareaHTMLAttributes,
} from 'react';
import { tokenize, type Language } from './highlight';
import { Icon } from './icons';

export function Button({ className = '', ...props }: ButtonHTMLAttributes<HTMLButtonElement>) {
  return <button className={`btn ${className}`.trim()} {...props} />;
}

export function FileButton({
  className = '',
  children,
  input,
  ...props
}: Omit<LabelHTMLAttributes<HTMLLabelElement>, 'htmlFor'> & { input: InputHTMLAttributes<HTMLInputElement> }) {
  return (
    <label className={`btn file-button ${className}`.trim()} {...props}>
      {children}
      <input type="file" {...input} />
    </label>
  );
}

export const TextInput = forwardRef<HTMLInputElement, InputHTMLAttributes<HTMLInputElement>>(function TextInput(
  { className = '', type = 'text', ...props },
  ref,
) {
  return <input ref={ref} type={type} className={`input ${className}`.trim()} {...props} />;
});

export const TextArea = forwardRef<HTMLTextAreaElement, TextareaHTMLAttributes<HTMLTextAreaElement>>(function TextArea(
  { className = '', ...props },
  ref,
) {
  return <textarea ref={ref} className={`input ${className}`.trim()} {...props} />;
});

export const CodeEditor = forwardRef<
  HTMLTextAreaElement,
  TextareaHTMLAttributes<HTMLTextAreaElement> & { language?: Language }
>(function CodeEditor({ className = '', language = 'cpp', value, defaultValue, onChange, onScroll, ...props }, ref) {
  const [inner, setInner] = useState(String(defaultValue ?? ''));
  const code = value !== undefined ? String(value) : inner;
  // Uncoloured past 100 kB (a bench with meshes): a span per number would freeze the page.
  const tokens = useMemo(() => (code.length > 100_000 ? [{ type: 'plain' as const, value: code }] : tokenize(code, language)), [code, language]);
  return (
    <div className={`code-editor ${className}`.trim()}>
      <pre className="code-highlight" aria-hidden="true"><code>{tokens.map((t, i) => (t.type === 'plain' ? t.value : <span key={i} className={`tok-${t.type}`}>{t.value}</span>))}</code></pre>
      <TextArea
        ref={ref}
        className="code-input"
        spellCheck={false}
        {...props}
        {...(value !== undefined ? { value } : { defaultValue })}
        onChange={(e) => {
          if (value === undefined) setInner(e.target.value);
          onChange?.(e);
        }}
        onScroll={(e) => {
          const pre = e.currentTarget.previousElementSibling as HTMLElement | null;
          if (pre) {
            pre.scrollTop = e.currentTarget.scrollTop;
            pre.scrollLeft = e.currentTarget.scrollLeft;
          }
          onScroll?.(e);
        }}
      />
    </div>
  );
});

export function Checkbox({ className = '', ...props }: Omit<InputHTMLAttributes<HTMLInputElement>, 'type'>) {
  return (
    <span className={`checkbox ${className}`}>
      <input type="checkbox" {...props} />
      <span className="checkbox-box" aria-hidden="true">
        <Icon name="check" />
      </span>
    </span>
  );
}

export function NumberInput({
  value,
  onCommit,
  step = 1,
  min,
  max,
}: {
  value: number;
  onCommit: (value: number) => void;
  step?: number | 'any';
  min?: number;
  max?: number;
}) {
  const [text, setText] = useState(String(value));
  const input = useRef<HTMLInputElement>(null);
  useEffect(() => setText(String(value)), [value]);
  const clampValue = (n: number) => Math.min(max ?? Infinity, Math.max(min ?? -Infinity, n));
  const commit = (raw: string) => {
    const n = Number(raw);
    if (raw.trim() === '' || !Number.isFinite(n)) return setText(String(value));
    if (n !== value) onCommit(clampValue(n));
  };
  const nudge = (dir: 1 | -1) => {
    const base = Number(text);
    const delta = typeof step === 'number' ? step : 1;
    const next = clampValue(Math.round(((Number.isFinite(base) ? base : value) + dir * delta) * 1e9) / 1e9);
    setText(String(next));
    onCommit(next);
  };
  return (
    <span className="number-input">
      <input
        ref={input}
        type="number"
        className="input"
        value={text}
        step={step}
        min={min}
        max={max}
        onChange={(e) => setText(e.target.value)}
        onBlur={(e) => commit(e.target.value)}
        onKeyDown={(e) => {
          if (e.key === 'Enter') e.currentTarget.blur();
          else if (e.key === 'ArrowUp') (e.preventDefault(), nudge(1));
          else if (e.key === 'ArrowDown') (e.preventDefault(), nudge(-1));
        }}
      />
      <span className="number-steps">
        <Button type="button" tabIndex={-1} aria-label="Increase value" onClick={() => nudge(1)}>
          <Icon name="chevron-up" />
        </Button>
        <Button type="button" tabIndex={-1} aria-label="Decrease value" onClick={() => nudge(-1)}>
          <Icon name="chevron-down" />
        </Button>
      </span>
    </span>
  );
}

type SelectOption = { value: string; label: string; disabled?: boolean };
type SelectGroup = { label?: string; options: SelectOption[] };

const textOf = (node: ReactNode): string =>
  Children.toArray(node)
    .map((c) =>
      typeof c === 'string' || typeof c === 'number'
        ? String(c)
        : isValidElement(c)
          ? textOf((c.props as { children?: ReactNode }).children)
          : '',
    )
    .join('');

function parseOptions(children: ReactNode): SelectGroup[] {
  const groups: SelectGroup[] = [];
  const optionOf = (el: React.ReactElement): SelectOption => {
    const p = el.props as { value?: string | number; disabled?: boolean; children?: ReactNode };
    const label = textOf(p.children);
    return { value: p.value !== undefined ? String(p.value) : label, label, disabled: p.disabled };
  };
  for (const child of Children.toArray(children)) {
    if (!isValidElement(child)) continue;
    if (child.type === 'option') {
      if (!groups.length || groups.at(-1)!.label !== undefined) groups.push({ options: [] });
      groups.at(-1)!.options.push(optionOf(child));
    } else if (child.type === 'optgroup') {
      const p = child.props as { label?: string; children?: ReactNode };
      groups.push({ label: p.label, options: Children.toArray(p.children).filter(isValidElement).filter((c) => c.type === 'option').map(optionOf) });
    }
  }
  return groups;
}

export function Select({
  className = '',
  children,
  value,
  onChange,
  onKeyDown,
  onMouseDown,
  onBlur,
  ...props
}: SelectHTMLAttributes<HTMLSelectElement> & { children: ReactNode }) {
  const [open, setOpen] = useState(false);
  const [active, setActive] = useState(0);
  const [menuStyle, setMenuStyle] = useState<CSSProperties>({});
  const wrap = useRef<HTMLSpanElement>(null);
  const select = useRef<HTMLSelectElement>(null);
  const menu = useRef<HTMLDivElement>(null);
  const groups = parseOptions(children);
  const options = groups.flatMap((g) => g.options);
  const current = Array.isArray(value) ? String(value[0] ?? '') : value === undefined ? undefined : String(value);
  const selectedIndex = options.findIndex((o) => o.value === current);

  const show = (el: HTMLSelectElement) => {
    const r = el.getBoundingClientRect();
    const below = window.innerHeight - r.bottom - 8;
    const above = r.top - 8;
    const up = below < 180 && above > below;
    const maxHeight = Math.max(96, Math.min(280, up ? above : below));
    const left = Math.max(8, Math.min(r.left, window.innerWidth - 8 - Math.max(r.width, 200)));
    setMenuStyle({
      left,
      ...(up ? { bottom: window.innerHeight - r.top + 4 } : { top: r.bottom + 4 }),
      minWidth: r.width,
      maxHeight,
    });
    const first = options.findIndex((o) => !o.disabled);
    setActive(selectedIndex >= 0 ? selectedIndex : Math.max(0, first));
    setOpen(true);
    el.focus();
  };

  useEffect(() => {
    if (!open) return;
    const onDown = (e: PointerEvent) => {
      const t = e.target as Node;
      if (wrap.current?.contains(t) || menu.current?.contains(t)) return;
      setOpen(false);
    };
    const onScroll = (e: Event) => {
      if (e.target instanceof Node && menu.current?.contains(e.target)) return;
      setOpen(false);
    };
    const onResize = () => setOpen(false);
    document.addEventListener('pointerdown', onDown);
    window.addEventListener('scroll', onScroll, true);
    window.addEventListener('resize', onResize);
    return () => {
      document.removeEventListener('pointerdown', onDown);
      window.removeEventListener('scroll', onScroll, true);
      window.removeEventListener('resize', onResize);
    };
  }, [open]);

  useEffect(() => {
    if (open) menu.current?.querySelector('.select-option.active')?.scrollIntoView({ block: 'nearest' });
  }, [open, active]);

  const step = (from: number, delta: 1 | -1) => {
    if (!options.length) return;
    let i = from;
    for (let k = 0; k < options.length; k++) {
      i = (i + delta + options.length) % options.length;
      if (!options[i].disabled) return setActive(i);
    }
  };
  const edge = (from: 1 | -1) => {
    if (from > 0) {
      const i = options.findIndex((o) => !o.disabled);
      if (i >= 0) setActive(i);
      return;
    }
    for (let i = options.length - 1; i >= 0; i--) {
      if (!options[i].disabled) return setActive(i);
    }
  };
  const choose = (index: number) => {
    const option = options[index];
    if (!option || option.disabled) return;
    setOpen(false);
    if (option.value !== current) onChange?.({ target: { value: option.value }, currentTarget: { value: option.value } } as ChangeEvent<HTMLSelectElement>);
  };

  return (
    <span ref={wrap} className={`select-wrap ${className}${open ? ' open' : ''}`.trim()}>
      <select
        ref={select}
        className="input select-trigger"
        {...props}
        value={value}
        onChange={(e) => {
          onChange?.(e);
          setOpen(false);
        }}
        onMouseDown={(e) => {
          onMouseDown?.(e);
          if (e.defaultPrevented || e.currentTarget.disabled) return;
          e.preventDefault();
          if (open) setOpen(false);
          else show(e.currentTarget);
        }}
        onKeyDown={(e) => {
          onKeyDown?.(e);
          if (e.defaultPrevented) return;
          if (!open) {
            if (['ArrowDown', 'ArrowUp', 'Enter', ' '].includes(e.key)) {
              e.preventDefault();
              show(e.currentTarget);
            }
            return;
          }
          if (e.key === 'ArrowDown') (e.preventDefault(), step(active, 1));
          else if (e.key === 'ArrowUp') (e.preventDefault(), step(active, -1));
          else if (e.key === 'Home') (e.preventDefault(), edge(1));
          else if (e.key === 'End') (e.preventDefault(), edge(-1));
          else if (e.key === 'Enter' || e.key === ' ') (e.preventDefault(), choose(active));
          else if (e.key === 'Escape') (e.preventDefault(), setOpen(false));
          else if (e.key === 'Tab') setOpen(false);
        }}
        onBlur={(e) => {
          onBlur?.(e);
          if (!menu.current?.contains(e.relatedTarget as Node)) setOpen(false);
        }}
      >
        {children}
      </select>
      <Icon name="chevron-down" className="select-chevron" />
      {open && (
        <div
          ref={menu}
          className="select-menu"
          style={menuStyle}
          role="listbox"
          onMouseDown={(e) => e.preventDefault()}
        >
          {groups.map((group, gi) => (
            <div key={gi} className="select-group">
              {group.label && <div className="select-group-label">{group.label}</div>}
              {group.options.map((option) => {
                const index = options.indexOf(option);
                return (
                  <div
                    key={option.value}
                    role="option"
                    aria-selected={option.value === current}
                    aria-disabled={option.disabled || undefined}
                    className={`select-option${option.value === current ? ' on' : ''}${index === active ? ' active' : ''}${option.disabled ? ' disabled' : ''}`}
                    onMouseEnter={() => !option.disabled && setActive(index)}
                    onClick={() => choose(index)}
                  >
                    <span>{option.label}</span>
                    {option.value === current && <Icon name="check" />}
                  </div>
                );
              })}
            </div>
          ))}
        </div>
      )}
    </span>
  );
}
