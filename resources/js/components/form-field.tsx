import type { ComponentProps } from 'react';

import { Input } from '@/components/ui/input';
import { Label } from '@/components/ui/label';

/**
 * A labelled input with its validation error, built from shadcn/ui's Label and Input.
 */
export function FormField({
    label,
    error,
    name,
    ...input
}: { label: string; error?: string; name: string } & ComponentProps<typeof Input>) {
    return (
        <div className="grid gap-2">
            <Label htmlFor={name}>{label}</Label>
            <Input id={name} name={name} aria-invalid={error ? true : undefined} {...input} />
            {error && <p className="text-sm text-destructive">{error}</p>}
        </div>
    );
}
