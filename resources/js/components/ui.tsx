import type { InputHTMLAttributes, ReactNode } from 'react';

export function Field({
    label,
    error,
    ...input
}: { label: string; error?: string } & InputHTMLAttributes<HTMLInputElement>) {
    return (
        <label className="block">
            <span className="text-sm font-medium text-zinc-700">{label}</span>
            <input
                {...input}
                className="mt-1 block w-full rounded-md border border-zinc-300 px-3 py-2 text-sm shadow-xs focus:border-zinc-900 focus:outline-none"
            />
            {error && <span className="mt-1 block text-sm text-red-600">{error}</span>}
        </label>
    );
}

export function Button({
    children,
    variant = 'primary',
    ...props
}: {
    children: ReactNode;
    variant?: 'primary' | 'secondary' | 'danger';
} & React.ButtonHTMLAttributes<HTMLButtonElement>) {
    const styles = {
        primary: 'bg-zinc-900 text-white hover:bg-zinc-700',
        secondary: 'border border-zinc-300 bg-white text-zinc-900 hover:bg-zinc-50',
        danger: 'bg-red-600 text-white hover:bg-red-500',
    }[variant];

    return (
        <button
            {...props}
            className={`rounded-md px-4 py-2 text-sm font-medium disabled:opacity-50 ${styles} ${props.className ?? ''}`}
        >
            {children}
        </button>
    );
}

export function Card({ title, children }: { title: string; children: ReactNode }) {
    return (
        <section className="rounded-lg border border-zinc-200 bg-white p-6 shadow-xs">
            <h2 className="text-base font-semibold text-zinc-900">{title}</h2>
            <div className="mt-4 space-y-4 text-sm text-zinc-700">{children}</div>
        </section>
    );
}
