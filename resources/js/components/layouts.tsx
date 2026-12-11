import { Form, Link } from '@inertiajs/react';
import type { ReactNode } from 'react';

export function AuthLayout({
    title,
    description,
    children,
}: {
    title: string;
    description: string;
    children: ReactNode;
}) {
    return (
        <div className="flex min-h-screen items-center justify-center bg-zinc-50 px-6">
            <main className="w-full max-w-sm">
                <p className="text-sm font-semibold tracking-wide text-zinc-500">CWH3 Cloud</p>
                <h1 className="mt-2 text-2xl font-semibold text-zinc-900">{title}</h1>
                <p className="mt-1 text-sm text-zinc-600">{description}</p>
                <div className="mt-6">{children}</div>
            </main>
        </div>
    );
}

export function AppLayout({ title, children }: { title: string; children: ReactNode }) {
    return (
        <div className="min-h-screen bg-zinc-50">
            <header className="border-b border-zinc-200 bg-white">
                <nav className="mx-auto flex max-w-5xl items-center gap-6 px-6 py-3 text-sm">
                    <Link href="/" className="font-semibold text-zinc-900">
                        CWH3 Cloud
                    </Link>
                    <Link href="/settings/security" className="text-zinc-600 hover:text-zinc-900">
                        Security
                    </Link>
                    <Form action="/logout" method="post" className="ml-auto">
                        <button type="submit" className="text-zinc-600 hover:text-zinc-900">
                            Log out
                        </button>
                    </Form>
                </nav>
            </header>
            <main className="mx-auto max-w-5xl space-y-6 px-6 py-8">
                <h1 className="text-2xl font-semibold text-zinc-900">{title}</h1>
                {children}
            </main>
        </div>
    );
}
