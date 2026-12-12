import { Form, Link, usePage } from '@inertiajs/react';
import type { ReactNode } from 'react';

import { Button } from '@/components/ui/button';
import { Card, CardContent, CardDescription, CardHeader, CardTitle } from '@/components/ui/card';
import { cn } from '@/lib/utils';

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
        <div className="flex min-h-screen items-center justify-center bg-muted px-6">
            <main className="w-full max-w-sm space-y-4">
                <p className="text-center text-sm font-semibold text-muted-foreground">CWH3 Cloud</p>
                <Card>
                    <CardHeader>
                        <CardTitle className="text-xl">{title}</CardTitle>
                        <CardDescription>{description}</CardDescription>
                    </CardHeader>
                    <CardContent>{children}</CardContent>
                </Card>
            </main>
        </div>
    );
}

function NavLink({ href, children }: { href: string; children: ReactNode }) {
    const { url } = usePage();
    const isCurrent = href === '/' ? url === '/' : url.startsWith(href);

    return (
        <Link
            href={href}
            aria-current={isCurrent ? 'page' : undefined}
            className={cn(
                'text-sm transition-colors hover:text-foreground',
                isCurrent ? 'font-medium text-foreground' : 'text-muted-foreground',
            )}
        >
            {children}
        </Link>
    );
}

export function AppLayout({ title, children }: { title: string; children: ReactNode }) {
    return (
        <div className="min-h-screen bg-muted">
            <header className="border-b bg-background">
                <nav className="mx-auto flex h-14 max-w-5xl items-center gap-6 px-6">
                    <Link href="/" className="font-semibold">
                        CWH3 Cloud
                    </Link>
                    <NavLink href="/">Dashboard</NavLink>
                    <NavLink href="/settings/security">Security</NavLink>
                    <Form action="/logout" method="post" className="ml-auto">
                        <Button type="submit" variant="ghost" size="sm">
                            Log out
                        </Button>
                    </Form>
                </nav>
            </header>
            <main className="mx-auto max-w-5xl space-y-6 px-6 py-8">
                <h1 className="text-2xl font-semibold tracking-tight">{title}</h1>
                {children}
            </main>
        </div>
    );
}
