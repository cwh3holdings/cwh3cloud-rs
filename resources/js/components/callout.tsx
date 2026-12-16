import { X } from 'lucide-react';
import type { ReactNode } from 'react';

import { cn } from '@/lib/utils';

const VARIANTS = {
    destructive: 'border-red-400/30 bg-red-50 text-red-800 dark:bg-red-400/15 dark:text-red-200',
    success: 'border-emerald-400/30 bg-emerald-50 text-emerald-800 dark:bg-emerald-400/15 dark:text-emerald-200',
    warning: 'border-amber-400/30 bg-amber-50 text-amber-800 dark:bg-amber-400/15 dark:text-amber-200',
    zinc: 'border-zinc-200 bg-zinc-50 text-zinc-700 dark:border-zinc-700 dark:bg-white/5 dark:text-zinc-200',
};

export function Callout({
    variant = 'zinc',
    icon,
    heading,
    children,
    onDismiss,
}: {
    variant?: keyof typeof VARIANTS;
    icon?: ReactNode;
    heading: string;
    children?: ReactNode;
    /** Adds a button that hides the callout. */
    onDismiss?: () => void;
}) {
    return (
        <div
            className={cn(
                'flex gap-3 rounded-lg border p-4 text-sm [&_svg]:mt-0.5 [&_svg]:size-4 [&_svg]:shrink-0',
                VARIANTS[variant],
            )}
        >
            {icon}
            <div className="flex-1 space-y-1">
                <p className="font-medium">{heading}</p>
                {children && <div className="opacity-90">{children}</div>}
            </div>
            {onDismiss && (
                <button
                    type="button"
                    onClick={onDismiss}
                    aria-label="Dismiss"
                    className="-m-1 h-fit rounded p-1 opacity-70 hover:opacity-100"
                >
                    <X />
                </button>
            )}
        </div>
    );
}
