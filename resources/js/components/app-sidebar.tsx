import { Link, router, usePage } from '@inertiajs/react';
import { Bell, BookOpenText, ChevronsUpDown, FolderGit2, House, LogOut, PlusCircle, Settings } from 'lucide-react';
import { useEffect } from 'react';

import { AppLogoIcon } from '@/components/app-logo-icon';
import { SiteIcon } from '@/components/site-icon';
import { Avatar, AvatarFallback } from '@/components/ui/avatar';
import {
    DropdownMenu,
    DropdownMenuContent,
    DropdownMenuItem,
    DropdownMenuLabel,
    DropdownMenuSeparator,
    DropdownMenuTrigger,
} from '@/components/ui/dropdown-menu';
import {
    Sidebar,
    SidebarContent,
    SidebarFooter,
    SidebarGroup,
    SidebarGroupLabel,
    SidebarHeader,
    SidebarMenu,
    SidebarMenuBadge,
    SidebarMenuButton,
    SidebarMenuItem,
} from '@/components/ui/sidebar';
import type { SharedProps } from '@/types/shared';

const REFRESH_MS = 30_000;
const REPOSITORY_URL = 'https://github.com/cwh3holdings/cwh3cloud-rs';

function initials(name: string): string {
    return name
        .split(/\s+/)
        .filter(Boolean)
        .slice(0, 2)
        .map((part) => part[0]?.toUpperCase())
        .join('');
}

/** What needs a look on the Alerts page: that alerts can't be sent, how many are open, or that they're off. */
function AlertsBadge({ status }: { status: SharedProps['alert_status'] }) {
    const isFailing = status?.is_failing ?? false;

    // Goes away by itself once alerts work again, whatever page is open.
    useEffect(() => {
        if (!isFailing) {
            return;
        }
        const timer = window.setInterval(() => router.reload({ only: ['alert_status'] }), REFRESH_MS);

        return () => window.clearInterval(timer);
    }, [isFailing]);

    const isRed = status !== null && (status.is_failing || status.open > 0);
    if (!status || (!isRed && status.is_on)) {
        return null;
    }

    return (
        <SidebarMenuBadge className={isRed ? 'bg-red-600 text-white! dark:bg-red-500' : 'text-zinc-500'}>
            {status.is_failing ? 'Not working' : status.open > 0 ? status.open : 'Off'}
        </SidebarMenuBadge>
    );
}

export function AppSidebar() {
    const { url, props } = usePage<SharedProps>();
    const user = props.auth.user;
    const [, section, currentSite] = url.split(/[/?#]/);

    return (
        <Sidebar>
            <SidebarHeader>
                <SidebarMenu>
                    <SidebarMenuItem>
                        <SidebarMenuButton size="lg" asChild>
                            <Link href="/">
                                <span className="flex aspect-square size-8 items-center justify-center rounded-md bg-[#b7410e] text-white">
                                    <AppLogoIcon className="size-5" />
                                </span>
                                <span className="text-sm font-medium">CWH3 Cloud</span>
                            </Link>
                        </SidebarMenuButton>
                    </SidebarMenuItem>
                </SidebarMenu>
            </SidebarHeader>

            <SidebarContent>
                <SidebarGroup>
                    <SidebarGroupLabel>Platform</SidebarGroupLabel>
                    <SidebarMenu>
                        <SidebarMenuItem>
                            <SidebarMenuButton asChild isActive={url === '/'}>
                                <Link href="/">
                                    <House />
                                    <span>Dashboard</span>
                                </Link>
                            </SidebarMenuButton>
                        </SidebarMenuItem>
                        <SidebarMenuItem>
                            <SidebarMenuButton asChild isActive={section === 'alerts'}>
                                <Link href="/alerts">
                                    <Bell />
                                    <span>Alerts</span>
                                </Link>
                            </SidebarMenuButton>
                            <AlertsBadge status={props.alert_status} />
                        </SidebarMenuItem>
                        <SidebarMenuItem>
                            <SidebarMenuButton asChild isActive={url === '/sites/create'}>
                                <Link href="/sites/create">
                                    <PlusCircle />
                                    <span>Create a Site</span>
                                </Link>
                            </SidebarMenuButton>
                        </SidebarMenuItem>
                    </SidebarMenu>
                </SidebarGroup>

                {props.sidebar_sites.length > 0 && (
                    <SidebarGroup>
                        <SidebarGroupLabel>Sites</SidebarGroupLabel>
                        <SidebarMenu>
                            {props.sidebar_sites.map((site) => (
                                <SidebarMenuItem key={site.name}>
                                    <SidebarMenuButton
                                        asChild
                                        isActive={section === 'sites' && currentSite === site.name}
                                    >
                                        <Link href={`/sites/${site.name}`}>
                                            <SiteIcon domain={site.domain} />
                                            <span>{site.name}</span>
                                        </Link>
                                    </SidebarMenuButton>
                                </SidebarMenuItem>
                            ))}
                        </SidebarMenu>
                    </SidebarGroup>
                )}

                <SidebarGroup className="mt-auto">
                    <SidebarMenu>
                        <SidebarMenuItem>
                            <SidebarMenuButton asChild>
                                <a href={REPOSITORY_URL} target="_blank" rel="noreferrer">
                                    <FolderGit2 />
                                    <span>Repository</span>
                                </a>
                            </SidebarMenuButton>
                        </SidebarMenuItem>
                        <SidebarMenuItem>
                            <SidebarMenuButton asChild>
                                <a
                                    href={`${REPOSITORY_URL}/blob/main/server/README.md`}
                                    target="_blank"
                                    rel="noreferrer"
                                >
                                    <BookOpenText />
                                    <span>Documentation</span>
                                </a>
                            </SidebarMenuButton>
                        </SidebarMenuItem>
                    </SidebarMenu>
                </SidebarGroup>
            </SidebarContent>

            {user && (
                <SidebarFooter>
                    <SidebarMenu>
                        <SidebarMenuItem>
                            <DropdownMenu>
                                <DropdownMenuTrigger asChild>
                                    <SidebarMenuButton size="lg">
                                        <Avatar className="size-8 rounded-md">
                                            <AvatarFallback className="rounded-md">
                                                {initials(user.name)}
                                            </AvatarFallback>
                                        </Avatar>
                                        <span className="truncate">{user.name}</span>
                                        <ChevronsUpDown className="ml-auto" />
                                    </SidebarMenuButton>
                                </DropdownMenuTrigger>
                                <DropdownMenuContent side="top" align="start" className="w-56">
                                    <DropdownMenuLabel className="font-normal">
                                        <p className="font-medium">{user.name}</p>
                                        <p className="truncate text-xs text-muted-foreground">{user.email}</p>
                                    </DropdownMenuLabel>
                                    <DropdownMenuSeparator />
                                    <DropdownMenuItem asChild>
                                        <Link href="/settings/profile">
                                            <Settings />
                                            Settings
                                        </Link>
                                    </DropdownMenuItem>
                                    <DropdownMenuItem onSelect={() => router.post('/logout')}>
                                        <LogOut />
                                        Log out
                                    </DropdownMenuItem>
                                </DropdownMenuContent>
                            </DropdownMenu>
                        </SidebarMenuItem>
                    </SidebarMenu>
                </SidebarFooter>
            )}
        </Sidebar>
    );
}
