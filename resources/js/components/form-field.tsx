import type { ComponentProps } from 'react';

import { Input } from '@/components/ui/input';
import { Label } from '@/components/ui/label';

/**
 * A labelled input with its description and validation error, laid out like the Console's other forms.
 */
export function FormField({
    label,
    error,
    description,
    name,
    ...input
}: { label: string; error?: string; description?: string; name: string } & ComponentProps<typeof Input>) {
    return (
        <div className="grid gap-2">
            <Label htmlFor={name} className="leading-tight">
                {label}
            </Label>
            {description && <p className="text-sm text-zinc-500 dark:text-white/60">{description}</p>}
            <Input id={name} name={name} aria-invalid={error ? true : undefined} {...input} />
            {error && <p className="text-sm font-medium text-red-500 dark:text-red-400">{error}</p>}
        </div>
    );
}
