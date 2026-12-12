import type { ComponentProps, ReactNode } from 'react';

import { cn } from '@/lib/utils';

const HEADING_SIZES = {
    xl: 'text-2xl',
    lg: 'text-base',
    base: 'text-sm',
};

export function Heading({
    size = 'base',
    level,
    className,
    children,
}: {
    size?: keyof typeof HEADING_SIZES;
    level?: 1 | 2 | 3;
    className?: string;
    children: ReactNode;
}) {
    const Tag = level ? (`h${level}` as const) : 'div';

    return (
        <Tag className={cn('font-medium text-zinc-800 dark:text-white', HEADING_SIZES[size], className)}>
            {children}
        </Tag>
    );
}

export function Text({ className, ...props }: ComponentProps<'p'>) {
    return <p className={cn('text-sm text-zinc-500 dark:text-white/70', className)} {...props} />;
}

export function Subheading({ className, ...props }: ComponentProps<'p'>) {
    return <Text className={cn('mt-2', className)} {...props} />;
}

export function TextLink({ className, ...props }: ComponentProps<'a'>) {
    return (
        <a
            className={cn(
                'font-medium text-zinc-800 underline decoration-zinc-800/20 underline-offset-[6px] hover:decoration-current dark:text-white dark:decoration-white/20',
                className,
            )}
            {...props}
        />
    );
}

/** The bordered box the Console uses for every card and list entry. */
export const panel = 'rounded-xl border border-zinc-200 p-4 dark:border-zinc-700';

/** A whole panel that opens a page. */
export const linkedPanel = cn(panel, 'hover:bg-zinc-50 dark:hover:bg-zinc-700/50');

export function SectionHeader({ title, children }: { title: string; children?: ReactNode }) {
    return (
        <div className="flex flex-wrap items-baseline justify-between gap-2">
            <Heading size="lg" level={2}>
                {title}
            </Heading>
            {children}
        </div>
    );
}
