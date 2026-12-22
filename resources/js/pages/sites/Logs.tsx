import { router } from '@inertiajs/react';
import { ChevronsDown, RefreshCw, Search, TriangleAlert } from 'lucide-react';
import { useMemo, useState } from 'react';

import { Callout } from '@/components/callout';
import { AppLayout } from '@/components/layouts';
import { ServerUpdateFix } from '@/components/server-update';
import { Text, TextLink } from '@/components/typography';
import { Badge } from '@/components/ui/badge';
import { Button } from '@/components/ui/button';
import { Input } from '@/components/ui/input';
import { Label } from '@/components/ui/label';
import { Tooltip, TooltipContent, TooltipTrigger } from '@/components/ui/tooltip';
import { formatBytes } from '@/lib/bytes';
import { timeAgo } from '@/lib/time';

/** The most entries the page shows at once. */
const MAX_ENTRIES = 300;

type Level = 'error' | 'warning' | 'info' | 'debug' | 'trace';

type Entry = {
    time: string | null;
    level: Level | null;
    source: 'systemd' | 'worker' | 'scheduler' | null;
    summary: string;
    text: string;
};

type Props = {
    site: { name: string };
    entries: Entry[] | null;
    is_whole: boolean;
} & (
    | { log: 'journal'; lines: number; max_lines: number }
    | { log: 'requests'; bytes: number; max_bytes: number; log_size: number | null }
);

type Log = Props['log'];

type Shown = 'all' | 'warning' | 'error';

const LEVEL_COLORS = {
    error: 'red',
    warning: 'amber',
    info: 'blue',
    debug: 'zinc',
    trace: 'zinc',
} as const;

const SOURCE_LABELS = {
    systemd: 'Service',
    worker: 'Worker',
    scheduler: 'Scheduler',
} as const;

function isShown(entry: Entry, shown: Shown): boolean {
    if (shown === 'error') {
        return entry.level === 'error';
    }
    if (shown === 'warning') {
        return entry.level === 'error' || entry.level === 'warning';
    }
    return true;
}

function plural(count: number, word: string): string {
    return `${count} ${word}${count === 1 ? '' : 's'}`;
}

export default function Logs(props: Props) {
    const { site, entries, is_whole } = props;
    const [shown, setShown] = useState<Shown>('all');
    const [search, setSearch] = useState('');

    const matching = useMemo(() => {
        const needle = search.trim().toLowerCase();
        return (entries ?? []).filter(
            (entry) => isShown(entry, shown) && (needle === '' || entry.text.toLowerCase().includes(needle)),
        );
    }, [entries, shown, search]);

    const read = (query: { log?: Log; lines?: number; bytes?: number }) =>
        router.get(
            `/sites/${site.name}/logs`,
            { ...(props.log === 'requests' ? { log: 'requests' } : {}), ...query },
            {
                preserveScroll: true,
                preserveState: true,
            },
        );

    const pick = (log: Log) =>
        router.get(`/sites/${site.name}/logs`, log === 'requests' ? { log } : {}, { preserveScroll: true });

    const isRequests = props.log === 'requests';

    return (
        <AppLayout
            title="Logs"
            description={
                <>
                    <TextLink href={`/sites/${site.name}`}>{site.name}</TextLink>
                    {
                        " · What the Site's app wrote while it ran and what systemd did to start and stop it, or every request its web server (Caddy) answered, newest first."
                    }
                </>
            }
        >
            <div className="flex flex-wrap items-end gap-3">
                <div className="w-full space-y-2 sm:w-56">
                    <Label htmlFor="log">Log</Label>
                    <select
                        id="log"
                        value={props.log}
                        onChange={(event) => pick(event.target.value as Log)}
                        className="h-10 w-full rounded-lg border border-zinc-200 bg-white px-3 text-base shadow-xs outline-none focus-visible:ring-2 focus-visible:ring-ring md:text-sm dark:border-white/10 dark:bg-white/10"
                    >
                        <option value="journal">App and service</option>
                        <option value="requests">Web requests (Caddy)</option>
                    </select>
                </div>
                <div className="w-full space-y-2 sm:w-48">
                    <Label htmlFor="shown">Show</Label>
                    <select
                        id="shown"
                        value={shown}
                        onChange={(event) => setShown(event.target.value as Shown)}
                        className="h-10 w-full rounded-lg border border-zinc-200 bg-white px-3 text-base shadow-xs outline-none focus-visible:ring-2 focus-visible:ring-ring md:text-sm dark:border-white/10 dark:bg-white/10"
                    >
                        <option value="all">Everything</option>
                        <option value="warning">Warnings and errors</option>
                        <option value="error">Errors only</option>
                    </select>
                </div>
                <div className="w-full space-y-2 sm:w-64">
                    <Label htmlFor="search">Search</Label>
                    <div className="relative">
                        <Search className="pointer-events-none absolute top-3 left-3 size-4 text-zinc-400" />
                        <Input
                            id="search"
                            value={search}
                            onChange={(event) => setSearch(event.target.value)}
                            autoComplete="off"
                            className="ps-9"
                        />
                    </div>
                </div>
                <Button variant="outline" className="sm:ms-auto" onClick={() => router.reload()}>
                    <RefreshCw />
                    Refresh
                </Button>
            </div>

            {entries === null ? (
                <Callout
                    variant="warning"
                    icon={<TriangleAlert />}
                    heading={isRequests ? "The access log couldn't be read" : "The logs couldn't be read"}
                >
                    The server didn't hand {isRequests ? 'it' : 'them'} over. If{' '}
                    {isRequests ? 'requests have' : 'logs have'} never shown here, the Console may not be allowed to
                    read {isRequests ? 'it' : 'them'} yet. <ServerUpdateFix />
                </Callout>
            ) : (
                <>
                    <Text>
                        {props.log === 'requests'
                            ? is_whole
                                ? 'The whole access log'
                                : `The last ${formatBytes(props.bytes)} of the access log (${formatBytes(props.log_size ?? 0)})`
                            : is_whole
                              ? 'Everything the journal still has'
                              : `The last ${props.lines.toLocaleString()} lines`}
                        : {plural(entries.length, 'entry')}
                        {matching.length !== entries.length && `, ${matching.length.toLocaleString()} shown`}.
                    </Text>

                    <div className="space-y-2">
                        {matching.length === 0 ? (
                            <Text>
                                {entries.length > 0
                                    ? 'No entries match.'
                                    : isRequests
                                      ? "Caddy hasn't logged a request for this Site yet."
                                      : 'Nothing in the journal yet.'}
                            </Text>
                        ) : (
                            matching.slice(0, MAX_ENTRIES).map((entry, index) => (
                                <details
                                    key={`${index}-${entry.time}-${entry.summary}`}
                                    className="rounded-xl border border-zinc-200 dark:border-zinc-700"
                                >
                                    <summary className="flex cursor-pointer flex-wrap items-center gap-x-3 gap-y-1 px-4 py-2">
                                        {entry.level && (
                                            <Badge variant={LEVEL_COLORS[entry.level]}>
                                                {entry.level.charAt(0).toUpperCase() + entry.level.slice(1)}
                                            </Badge>
                                        )}
                                        {entry.source && <Badge variant="zinc">{SOURCE_LABELS[entry.source]}</Badge>}
                                        <span className="min-w-0 flex-1 font-mono text-xs break-words text-zinc-800 dark:text-white">
                                            {entry.summary || '(no message)'}
                                        </span>
                                        {entry.time && (
                                            <Tooltip>
                                                <TooltipTrigger asChild>
                                                    <span className="text-xs text-zinc-500 dark:text-zinc-400">
                                                        {timeAgo(entry.time)}
                                                    </span>
                                                </TooltipTrigger>
                                                <TooltipContent>{entry.time}</TooltipContent>
                                            </Tooltip>
                                        )}
                                    </summary>
                                    <pre className="mx-4 mb-4 max-h-[32rem] overflow-auto rounded-lg bg-zinc-100 p-3 text-xs break-words whitespace-pre-wrap dark:bg-zinc-900">
                                        {entry.text}
                                    </pre>
                                </details>
                            ))
                        )}

                        {matching.length > MAX_ENTRIES && (
                            <Text>Showing the newest {MAX_ENTRIES}. Pick a level or search to narrow it down.</Text>
                        )}
                    </div>

                    {!is_whole &&
                        (props.log === 'requests' ? (
                            props.bytes < props.max_bytes ? (
                                <Button
                                    variant="outline"
                                    onClick={() => read({ bytes: Math.min(props.bytes * 2, props.max_bytes) })}
                                >
                                    <ChevronsDown />
                                    Show earlier entries
                                </Button>
                            ) : (
                                <Text>
                                    This is as far back as the page reads ({formatBytes(props.max_bytes)}). Earlier
                                    requests are still in the access log on the server.
                                </Text>
                            )
                        ) : props.lines < props.max_lines ? (
                            <Button
                                variant="outline"
                                onClick={() => read({ lines: Math.min(props.lines * 2, props.max_lines) })}
                            >
                                <ChevronsDown />
                                Show earlier entries
                            </Button>
                        ) : (
                            <Text>
                                This is as far back as the page reads ({props.max_lines.toLocaleString()} lines).
                                Earlier entries are still in the journal on the server.
                            </Text>
                        ))}
                </>
            )}
        </AppLayout>
    );
}
