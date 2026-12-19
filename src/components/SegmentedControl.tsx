import {
  useLayoutEffect,
  useRef,
  useState,
  type KeyboardEvent,
  type ReactNode,
} from "react";

export interface SegmentedControlOption<T extends string> {
  value: T;
  label: ReactNode;
  ariaLabel?: string;
  title?: string;
}

interface SegmentedControlProps<T extends string> {
  value: T;
  options: ReadonlyArray<SegmentedControlOption<T>>;
  onChange: (value: T) => void;
  ariaLabel?: string;
  mode?: "buttons" | "tabs" | "radio";
  className?: string;
  itemClassName?: string;
}

interface IndicatorGeometry {
  left: number;
  top: number;
  width: number;
  height: number;
  baseWidth: number;
  animate: boolean;
}

function sameGeometry(
  previous: IndicatorGeometry,
  next: Omit<IndicatorGeometry, "animate" | "baseWidth">,
): boolean {
  return (
    previous.left === next.left &&
    previous.top === next.top &&
    previous.width === next.width &&
    previous.height === next.height
  );
}

/**
 * Spring-sliding liquid glass SegmentedControl aligned directly with nanobot.
 */
export function SegmentedControl<T extends string>({
  value,
  options,
  onChange,
  ariaLabel,
  mode = "tabs",
  className,
  itemClassName,
}: SegmentedControlProps<T>) {
  const tabs = mode === "tabs";
  const radio = mode === "radio";
  const rovingFocus = tabs || radio;
  const rootRef = useRef<HTMLDivElement>(null);
  const itemRefs = useRef<Array<HTMLButtonElement | null>>([]);
  const previousValueRef = useRef<T | undefined>(undefined);
  const [indicator, setIndicator] = useState<IndicatorGeometry | null>(null);
  const selectedIndex = options.findIndex((option) => option.value === value);
  const optionValuesKey = options.map((option) => option.value).join("\u0000");

  useLayoutEffect(() => {
    const measure = (animate: boolean) => {
      const item = itemRefs.current[selectedIndex];
      if (!item) {
        setIndicator(null);
        return;
      }

      const next = {
        left: item.offsetLeft,
        top: item.offsetTop,
        width: item.offsetWidth,
        height: item.offsetHeight,
      };
      setIndicator((previous) => {
        if (previous && sameGeometry(previous, next)) return previous;
        const baseWidth = !animate || !previous?.width ? Math.max(next.width, 1) : previous.baseWidth;
        return { ...next, baseWidth, animate: Boolean(previous?.width) && animate };
      });
    };

    const valueChanged = previousValueRef.current !== undefined && previousValueRef.current !== value;
    measure(valueChanged);
    previousValueRef.current = value;

    const handleResize = () => measure(false);
    window.addEventListener("resize", handleResize);

    const observer = typeof ResizeObserver === "undefined" ? null : new ResizeObserver(handleResize);
    if (observer) {
      if (rootRef.current) observer.observe(rootRef.current);
      itemRefs.current.forEach((item) => {
        if (item) observer.observe(item);
      });
    }

    return () => {
      window.removeEventListener("resize", handleResize);
      observer?.disconnect();
    };
  }, [optionValuesKey, selectedIndex, value]);

  const handleKeyDown = (event: KeyboardEvent<HTMLButtonElement>, index: number) => {
    if (!rovingFocus) return;
    let nextIndex: number | null = null;
    if (event.key === "ArrowRight") nextIndex = (index + 1) % options.length;
    if (event.key === "ArrowLeft") nextIndex = (index - 1 + options.length) % options.length;
    if (radio && event.key === "ArrowDown") nextIndex = (index + 1) % options.length;
    if (radio && event.key === "ArrowUp") nextIndex = (index - 1 + options.length) % options.length;
    if (event.key === "Home") nextIndex = 0;
    if (event.key === "End") nextIndex = options.length - 1;
    if (nextIndex === null) return;

    event.preventDefault();
    const next = options[nextIndex];
    if (!next) return;
    onChange(next.value);
    itemRefs.current[nextIndex]?.focus();
  };

  return (
    <div
      ref={rootRef}
      role={tabs ? "tablist" : radio ? "radiogroup" : ariaLabel ? "group" : undefined}
      aria-label={ariaLabel}
      className={`nb-segmented-control${className ? ` ${className}` : ""}`}
    >
      {indicator ? (
        <span
          aria-hidden
          data-segmented-control-indicator=""
          data-animate={indicator.animate ? "true" : "false"}
          className="nb-segmented-indicator glass-control"
          style={{
            top: indicator.top,
            width: indicator.baseWidth,
            height: indicator.height,
            transformOrigin: "left center",
            translate: `${indicator.left}px 0`,
            scale: `${indicator.width / indicator.baseWidth} 1`,
          }}
        />
      ) : null}
      {options.map((option, index) => {
        const selected = value === option.value;
        return (
          <button
            ref={(item) => {
              itemRefs.current[index] = item;
            }}
            key={option.value}
            type="button"
            role={tabs ? "tab" : radio ? "radio" : undefined}
            aria-label={option.ariaLabel}
            aria-selected={tabs ? selected : undefined}
            aria-checked={radio ? selected : undefined}
            aria-pressed={rovingFocus ? undefined : selected}
            tabIndex={rovingFocus ? (selected || (selectedIndex < 0 && index === 0) ? 0 : -1) : undefined}
            title={option.title}
            onClick={() => onChange(option.value)}
            onKeyDown={(event) => handleKeyDown(event, index)}
            className={`nb-segmented-item${selected ? " is-selected" : " glass-item"}${itemClassName ? ` ${itemClassName}` : ""}`}
          >
            {option.label}
          </button>
        );
      })}
    </div>
  );
}
