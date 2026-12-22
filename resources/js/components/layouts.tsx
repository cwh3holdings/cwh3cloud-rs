import { Head, Link, usePage } from '@inertiajs/react';
import { useEffect, useState, type ReactNode } from 'react';

import { AppLogoIcon } from '@/components/app-logo-icon';
import { AppSidebar } from '@/components/app-sidebar';
import { ServerUpdatingNotice } from '@/components/server-update';
import { Heading, Subheading } from '@/components/typography';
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
        <div className="flex min-h-svh flex-col items-center justify-center gap-6 bg-white p-6 md:p-10 dark:bg-linear-to-b dark:from-neutral-950 dark:to-neutral-900">
            <Head title={title} />
            <div className="flex w-full max-w-sm flex-col gap-2">
                <Link href="/" className="mb-1 flex flex-col items-center gap-2 font-medium">
                    <AppLogoIcon className="size-9 text-black dark:text-white" />
                    <span className="sr-only">CWH3 Cloud</span>
                </Link>
                <div className="flex flex-col gap-6">
                    <div className="flex w-full flex-col text-center">
                        <Heading size="xl" level={1}>
                            {title}
                        </Heading>
                        <Subheading>{description}</Subheading>
                    </div>
                    {children}
                </div>
            </div>
        </div>
    );
}

/** The flash message, shown at the bottom right for a few seconds. */
function Toast() {
    const { status } = usePage<SharedProps>().props;
    const [visible, setVisible] = useState(Boolean(status));

    useEffect(() => {
        setVisible(Boolean(status));
        const timer = window.setTimeout(() => setVisible(false), 5000);
        return () => window.clearTimeout(timer);
    }, [status]);

    if (!status || !visible) {
        return null;
    }

    return (
        <div
            role="status"
            className="fixed right-6 bottom-6 z-50 max-w-sm rounded-xl border border-zinc-200 bg-white p-4 text-sm font-medium text-zinc-800 shadow-lg dark:border-zinc-600 dark:bg-zinc-700 dark:text-white"
        >
            {status}
        </div>
    );
}

export function AppLayout({
    title,
    description,
    actions,
    children,
}: {
    title: string;
    description?: ReactNode;
    actions?: ReactNode;
    children: ReactNode;
}) {
    return (
        <TooltipProvider>
            <Head title={title} />
            <SidebarProvider>
                <AppSidebar />
                {/* min-w-0: without it this flex item is at least as wide as its widest content, so a zoomed
                    database diagram (or any wide table) widens the page instead of scrolling in its own box. */}
                <SidebarInset className="min-w-0">
                    <header className="flex h-14 items-center border-b border-zinc-200 px-4 lg:hidden dark:border-zinc-700">
                        <SidebarTrigger />
                    </header>
                    <main className="flex w-full flex-1 flex-col gap-8 p-6 lg:p-8">
                        <div className="flex flex-wrap items-start justify-between gap-4">
                            <div>
                                <Heading size="xl" level={1}>
                                    {title}
                                </Heading>
                                {description && <Subheading>{description}</Subheading>}
                            </div>
                            {actions}
                        </div>
                        <ServerUpdatingNotice />
                        {children}
                    </main>
                </SidebarInset>
            </SidebarProvider>
            <Toast />
        </TooltipProvider>
    );
}
