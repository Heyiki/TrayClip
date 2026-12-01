import { useEffect, useRef, useState } from "react";
import { Input } from "@/components/ui/input";

interface DebouncedInputProps {
  id?: string;
  value: string;
  onChange: (value: string) => void;
  delay?: number;
  className?: string;
  placeholder?: string;
  type?: string;
  disabled?: boolean;
  title?: string;
}

export function DebouncedInput({
                                 id,
                                 value,
                                 onChange,
                                 delay = 500,
                                 className,
                                 placeholder,
                                 type = "text",
                                 disabled,
                                 title,
                               }: DebouncedInputProps) {
  const [localValue, setLocalValue] = useState(value);
  const timerRef = useRef<ReturnType<typeof setTimeout>>(undefined);

  // A confirmed save may arrive while a newer local draft still awaits debounce.
  useEffect(() => {
    if (timerRef.current === undefined) setLocalValue(value);
  }, [value]);

  const handleChange = (e: React.ChangeEvent<HTMLInputElement>) => {
    const next = e.target.value;
    setLocalValue(next);
    clearTimeout(timerRef.current);
    timerRef.current = setTimeout(() => {
      timerRef.current = undefined;
      onChange(next);
    }, delay);
  };

  useEffect(() => () => clearTimeout(timerRef.current), []);

  return (
      <Input
          id={id}
          type={type}
          className={className}
          placeholder={placeholder}
          disabled={disabled}
          title={title}
          value={localValue}
          onChange={handleChange}
          onBlur={() => {
            clearTimeout(timerRef.current);
            timerRef.current = undefined;
            if (localValue !== value) onChange(localValue);
          }}
      />
  );
}
