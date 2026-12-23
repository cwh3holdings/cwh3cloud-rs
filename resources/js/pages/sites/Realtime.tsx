import { router } from '@inertiajs/react';
import { useEffect, useState } from 'react';

import { AppLayout } from '@/components/layouts';
import { ServerUpdateFix } from '@/components/server-update';
import { SiteSetupNotice } from '@/components/site-setup-notice';
import { panel, SectionHeader, Text, TextLink } from '@/components/typography';
import {
    AlertDialog,
    AlertDialogAction,
    AlertDialogCancel,
    AlertDialogContent,
    AlertDialogDescription,
    AlertDialogFooter,
    AlertDialogHeader,
    AlertDialogTitle,
    AlertDialogTrigger,
} from '@/components/ui/alert-dialog';
import { Alert, AlertDescription, AlertTitle } from '@/components/ui/alert';
import { Badge } from '@/components/ui/badge';
import { Button } from '@/components/ui/button';
import { formatBytes } from '@/lib/bytes';

type Status = {
    enabled: boolean;
    state: string;
    memory: number | null;
    connections: number | null;
    max_connections: number | null;
    connection: string | null;
    host: string | null;
    key: string | null;
};

type Props = {
    site: {
        name: string;
        kind: 'rust' | 'php';
        domain: string;
        setup_status: 'queued' | 'running' | 'succeeded' | 'failed' | null;
    };
    can_use_realtime: boolean;
    realtime: Status | null;
};

const code = 'overflow-auto rounded-lg bg-zinc-100 p-3 text-xs dark:bg-zinc-900';

function StateBadge({ status }: { status: Status }) {
    if (!status.enabled) {
        return <Badge variant="zinc">Off</Badge>;
    }
    if (status.state === 'active') {
        return <Badge variant="green">Running</Badge>;
    }
    if (status.state === 'activating') {
        return <Badge variant="blue">Starting</Badge>;
    }

    return <Badge variant="red">Not running</Badge>;
}

function describe(status: Status, domain: string): string {
    if (!status.enabled) {
        return `Turning it on writes the Reverb settings into the Site's .env, sends the Site's Reverb paths on ${domain} to the server's Reverb, and restarts the Site.`;
    }
    if (status.state !== 'active') {
        return "Reverb isn't running. The server keeps trying to start it; Set up again shows why it can't.";
    }
    const memory =
        status.memory === null ? '' : `, using ${formatBytes(status.memory)} of memory for every Site together`;

    return `Running${memory}. It stays running so connections stay open.`;
}

function echoExample(status: Status, site: Props['site']): string {
    const lines = [
        "    broadcaster: 'reverb',",
        `    key: '${status.key ?? 'REVERB_APP_KEY'}',`,
        `    wsHost: '${status.host ?? site.domain}',`,
        '    wsPort: 443,',
        '    wssPort: 443,',
        '    forceTLS: true,',
        "    enabledTransports: ['ws', 'wss'],",
        // Laravel Rust's events have no App.Events in front of their names.
        ...(site.kind === 'rust' ? ['    namespace: false,'] : []),
    ];

    return `new Echo({\n${lines.join('\n')}\n})`;
}

export default function Realtime({ site, realtime: status, can_use_realtime: canUseRealtime }: Props) {
    const [switching, setSwitching] = useState(false);
    const enabled = status?.enabled ?? false;
    const isPhp = site.kind === 'php';

    useEffect(() => {
        if (!enabled) {
            return;
        }
        const timer = window.setInterval(() => router.reload({ only: ['realtime'] }), 10000);

        return () => window.clearInterval(timer);
    }, [enabled]);

    const switchRealtime = (action: 'on' | 'off') => {
        router.post(
            `/sites/${site.name}/realtime`,
            { action },
            {
                preserveScroll: true,
                onStart: () => setSwitching(true),
                onFinish: () => setSwitching(false),
            },
        );
    };

    return (
        <AppLayout
            title="Realtime"
            description={
                <>
                    <TextLink href={`/sites/${site.name}`}>{site.name}</TextLink>
                    {
                        " · Keeps browsers and phone apps connected to the Site, so it can push changes to them the moment they happen, such as a new message or an order's status."
                    }
                </>
            }
        >
            {!canUseRealtime ? (
                <SiteSetupNotice service="Realtime" site={site} />
            ) : status === null ? (
                <Alert variant="destructive">
                    <AlertTitle>Couldn't read Realtime from the Shared Server</AlertTitle>
                    <AlertDescription>
                        <ServerUpdateFix />
                    </AlertDescription>
                </Alert>
            ) : (
                <>
                    <div className={`${panel} space-y-3`}>
                        <div className="flex flex-wrap items-center gap-3">
                            <h2 className="font-medium">Reverb</h2>
                            <span className="ms-auto">
                                {switching ? <Badge variant="blue">Working…</Badge> : <StateBadge status={status} />}
                            </span>
                        </div>
                        <Text>{describe(status, site.domain)}</Text>
                        {status.enabled && (
                            <dl className="grid grid-cols-1 gap-3 text-sm sm:grid-cols-2">
                                <div>
                                    <dt className="text-zinc-500 dark:text-zinc-400">Connections now</dt>
                                    <dd className="font-medium">
                                        {status.connections ?? '—'}
                                        {status.max_connections !== null && ` of at most ${status.max_connections}`}
                                    </dd>
                                </div>
                                <div>
                                    <dt className="text-zinc-500 dark:text-zinc-400">Clients connect to</dt>
                                    <dd className="font-mono break-all">
                                        {status.host ? `wss://${status.host}` : 'not set'}
                                    </dd>
                                </div>
                                <div>
                                    <dt className="text-zinc-500 dark:text-zinc-400">App key (REVERB_APP_KEY)</dt>
                                    <dd className="font-mono break-all">{status.key ?? 'not set'}</dd>
                                </div>
                                <div>
                                    <dt className="text-zinc-500 dark:text-zinc-400">Broadcast connection</dt>
                                    <dd className="font-mono">{status.connection ?? 'not set'}</dd>
                                </div>
                            </dl>
                        )}
                        <div className="flex flex-wrap gap-3">
                            {status.enabled ? (
                                <>
                                    <Button variant="outline" disabled={switching} onClick={() => switchRealtime('on')}>
                                        Set up again
                                    </Button>
                                    <AlertDialog>
                                        <AlertDialogTrigger asChild>
                                            <Button variant="outline" disabled={switching}>
                                                Turn off Realtime
                                            </Button>
                                        </AlertDialogTrigger>
                                        <AlertDialogContent>
                                            <AlertDialogHeader>
                                                <AlertDialogTitle>Turn off {site.name}'s Realtime?</AlertDialogTitle>
                                                <AlertDialogDescription>
                                                    Connected browsers and apps are disconnected, and the Site's
                                                    broadcasts go nowhere until it is turned on again. The Site restarts
                                                    to read its new settings.
                                                </AlertDialogDescription>
                                            </AlertDialogHeader>
                                            <AlertDialogFooter>
                                                <AlertDialogCancel>Cancel</AlertDialogCancel>
                                                <AlertDialogAction onClick={() => switchRealtime('off')}>
                                                    Turn off
                                                </AlertDialogAction>
                                            </AlertDialogFooter>
                                        </AlertDialogContent>
                                    </AlertDialog>
                                </>
                            ) : (
                                <Button disabled={switching} onClick={() => switchRealtime('on')}>
                                    Turn on Realtime
                                </Button>
                            )}
                        </div>
                    </div>

                    {status.enabled && !switching && status.connection !== 'reverb' && (
                        <Alert>
                            <AlertTitle>The Site doesn't broadcast to Reverb</AlertTitle>
                            <AlertDescription>
                                Its .env has BROADCAST_CONNECTION={status.connection ?? '(not set)'}. Press Set up again
                                to put it back.
                            </AlertDescription>
                        </Alert>
                    )}

                    {status.enabled && !switching && status.connection === 'reverb' && status.host !== site.domain && (
                        <Alert>
                            <AlertTitle>Reverb is set up for another Domain</AlertTitle>
                            <AlertDescription>
                                Its .env has REVERB_HOST={status.host ?? '(not set)'}, but the Site's main Domain is{' '}
                                {site.domain}. Press Set up again to move it.
                            </AlertDescription>
                        </Alert>
                    )}

                    <div className="max-w-2xl space-y-2">
                        <SectionHeader title="How it works" />
                        <Text>
                            Reverb is Laravel's own WebSocket server. The Shared Server runs one for every Site, Rust
                            and PHP alike, and each Site has keys of its own, so it only reaches its own clients. It
                            uses the Site's Domain and HTTPS certificate and costs nothing extra. It runs only while a
                            Site has Realtime on, and all Sites together can have 900 connections open, shared out
                            evenly.
                        </Text>
                        <Text>
                            Connections drop for a moment when the server's web server reloads, such as when a Site is
                            created or a Domain changes, and clients reconnect by themselves. Turning Realtime off keeps
                            the keys, so apps already on phones work again when it is turned back on.
                        </Text>
                    </div>

                    <div className="max-w-2xl space-y-2">
                        <SectionHeader title="For the Site's app code" />
                        <Text>
                            There's nothing here for you to run. This note is for whoever writes the Site's app, usually
                            Claude Code.{' '}
                            {isPhp
                                ? 'Add broadcasting with php artisan install:broadcasting --reverb. The Site never runs reverb:start on the server. Events that implement ShouldBroadcastNow go out at once; ShouldBroadcast ones go through the Queue, so they need it turned on.'
                                : "Mark events with #[event(broadcast(...))]. The Site doesn't need laravel-rust's reverb feature on the server. Broadcasts go through the Queue, so turn it on, or add immediately to send them at once."}{' '}
                            Private channels are authorized in{' '}
                            {isPhp ? 'routes/channels.php' : 'src/routes/channels.rs'}.
                        </Text>
                        <Text>
                            A browser or phone app connects with laravel-echo and pusher-js. Builds are made on GitHub,
                            which doesn't have the Site's .env, so VITE_REVERB_ settings are empty there: use the values
                            below. The key isn't secret.
                        </Text>
                        <pre className={code}>{echoExample(status, site)}</pre>
                        <Text>
                            <TextLink
                                href={
                                    isPhp
                                        ? 'https://laravel.com/docs/13.x/broadcasting'
                                        : 'https://laravel.com/rust/docs/broadcasting'
                                }
                            >
                                Laravel: Broadcasting
                            </TextLink>
                        </Text>
                    </div>
                </>
            )}
        </AppLayout>
    );
}
