import { usePage } from '@inertiajs/react';
import type { ReactNode } from 'react';

import { AppSidebar } from '@/components/app-sidebar';
import { Alert, AlertDescription } from '@/components/ui/alert';
import { Card, CardContent, CardDescription, CardHeader, CardTitle } from '@/components/ui/card';
import { SidebarInset, SidebarProvider, SidebarTrigger } from '@/components/ui/sidebar';
import { TooltipProvider } from '@/components/ui/tooltip';
import type { SharedProps } from '@/types/shared';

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

export function AppLayout({
    title,
    description,
    children,
}: {
    title: string;
    description?: string;
    children: ReactNode;
}) {
    const { status } = usePage<SharedProps>().props;

    return (
        <TooltipProvider>
            <SidebarProvider>
                <AppSidebar />
                <SidebarInset>
                    <header className="flex h-12 items-center px-4 md:hidden">
                        <SidebarTrigger />
                    </header>
                    <main className="w-full max-w-6xl space-y-8 px-6 py-8 md:px-10 md:py-10">
                        <div className="space-y-1">
                            <h1 className="text-3xl font-semibold tracking-tight">{title}</h1>
                            {description && <p className="text-muted-foreground">{description}</p>}
                        </div>
                        {status && (
                            <Alert>
                                <AlertDescription>{status}</AlertDescription>
                            </Alert>
                        )}
                        {children}
                    </main>
                </SidebarInset>
            </SidebarProvider>
        </TooltipProvider>
    );
}
