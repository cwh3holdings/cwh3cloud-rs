import { Link, usePage } from '@inertiajs/react';
import type { ReactNode } from 'react';

import { AppLayout } from '@/components/layouts';
import { Heading, Subheading } from '@/components/typography';
import { Separator } from '@/components/ui/separator';
import { cn } from '@/lib/utils';

const PAGES = [
    { href: '/settings/profile', label: 'Profile' },
    { href: '/settings/security', label: 'Security' },
    { href: '/settings/appearance', label: 'Appearance' },
    { href: '/settings/alerts', label: 'Alerts' },
];

export function SettingsLayout({
    heading,
    subheading,
    notice,
    children,
}: {
    heading: string;
    subheading: string;
    notice?: ReactNode;
    children: ReactNode;
}) {
    const { url } = usePage();

    return (
        <AppLayout title="Settings" description="Manage your profile and account settings">
            <Separator className="-mt-2" />
            {notice}
            <div className="flex items-start max-md:flex-col">
                <nav aria-label="Settings" className="me-10 w-full space-y-0.5 pb-4 md:w-[220px]">
                    {PAGES.map((page) => (
                        <Link
                            key={page.href}
                            href={page.href}
                            className={cn(
                                'flex h-10 items-center rounded-lg px-3 text-sm font-medium',
                                url.startsWith(page.href)
                                    ? 'bg-zinc-800/5 text-zinc-800 dark:bg-white/7 dark:text-white'
                                    : 'text-zinc-500 hover:bg-zinc-800/5 hover:text-zinc-800 dark:text-white/80 dark:hover:bg-white/7 dark:hover:text-white',
                            )}
                        >
                            {page.label}
                        </Link>
                    ))}
                </nav>

                <Separator className="md:hidden" />

                <div className="flex-1 self-stretch max-md:pt-6">
                    <Heading>{heading}</Heading>
                    <Subheading>{subheading}</Subheading>
                    <div className="mt-5 w-full max-w-lg">{children}</div>
                </div>
            </div>
        </AppLayout>
    );
}
