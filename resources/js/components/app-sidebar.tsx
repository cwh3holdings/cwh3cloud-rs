import { Link, router, usePage } from '@inertiajs/react';
import {
    BookOpen,
    ChevronsUpDown,
    Cloud,
    FolderGit2,
    Globe,
    LayoutGrid,
    LogOut,
    PlusCircle,
    ShieldCheck,
} from 'lucide-react';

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
    SidebarMenuButton,
    SidebarMenuItem,
} from '@/components/ui/sidebar';
import type { SharedProps } from '@/types/shared';

const REPOSITORY_URL = 'https://github.com/cwh3holdings/cwh3cloud-rs';

function initials(name: string): string {
    return name
        .split(/\s+/)
        .filter(Boolean)
        .slice(0, 2)
        .map((part) => part[0]?.toUpperCase())
        .join('');
}

export function AppSidebar() {
    const { url, props } = usePage<SharedProps>();
    const user = props.auth.user;

    return (
        <Sidebar>
            <SidebarHeader>
                <SidebarMenu>
                    <SidebarMenuItem>
                        <SidebarMenuButton size="lg" asChild>
                            <Link href="/">
                                <span className="flex size-8 items-center justify-center rounded-md bg-primary text-primary-foreground">
                                    <Cloud className="size-4" />
                                </span>
                                <span className="font-semibold">CWH3 Cloud</span>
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
                                    <LayoutGrid />
                                    <span>Dashboard</span>
                                </Link>
                            </SidebarMenuButton>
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

                <SidebarGroup>
                    <SidebarGroupLabel>Sites</SidebarGroupLabel>
                    <SidebarMenu>
                        {props.site_names.length === 0 ? (
                            <p className="px-2 text-sm text-muted-foreground">No Sites yet</p>
                        ) : (
                            props.site_names.map((siteName) => (
                                <SidebarMenuItem key={siteName}>
                                    <SidebarMenuButton asChild isActive={url === `/sites/${siteName}`}>
                                        <Link href={`/sites/${siteName}`}>
                                            <Globe />
                                            <span>{siteName}</span>
                                        </Link>
                                    </SidebarMenuButton>
                                </SidebarMenuItem>
                            ))
                        )}
                    </SidebarMenu>
                </SidebarGroup>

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
                                    <BookOpen />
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
                                        <Link href="/settings/security">
                                            <ShieldCheck />
                                            Security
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
