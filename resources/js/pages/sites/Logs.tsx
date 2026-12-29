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

type Level = 'emergency' | 'alert' | 'critical' | 'error' | 'warning' | 'notice' | 'info' | 'debug' | 'trace';

type LogFile = { name: string; size: number; modified_at: string | null };

type Entry = {
    time: string | null;
    level: Level | null;
    source: 'systemd' | 'worker' | 'scheduler' | null;
    summary: string;
    text: string;
    /** What was asked for, when the entry is a web request. */
    request?: { method: string; host: string; path: string };
};

type Props = {
    site: { name: string; kind: 'rust' | 'php' };
    /** A PHP Site's log files, the one written to last first, or null when the server couldn't list them. */
    files: LogFile[] | null;
    entries: Entry[] | null;
    is_whole: boolean;
} & (
    | { log: 'file'; file: LogFile; bytes: number; max_bytes: number }
    | { log: 'journal'; lines: number; max_lines: number }
    | { log: 'requests'; bytes: number; max_bytes: number; log_size: number | null }
);

type Log = Props['log'];

type Shown = 'all' | 'warning' | 'error';

const LEVEL_COLORS = {
    emergency: 'red',
    alert: 'red',
    critical: 'red',
    error: 'red',
    warning: 'amber',
    notice: 'blue',
    info: 'blue',
    debug: 'zinc',
    trace: 'zinc',
} as const;

const SOURCE_LABELS = {
    systemd: 'Service',
    worker: 'Worker',
    scheduler: 'Scheduler',
} as const;

/** An entry whose level isn't known is always shown, so nothing unexpected is hidden. */
function isShown(entry: Entry, shown: Shown): boolean {
    if (shown === 'all' || entry.level === null) {
        return true;
    }
    return LEVEL_COLORS[entry.level] === 'red' || (shown === 'warning' && entry.level === 'warning');
}

/** Where the browser remembers the paths to hide, for every Site. */
const HIDDEN_PATHS_KEY = 'logs-hidden-paths';

/** Whether a path is one of those to hide, such as "/up, /build/*". `*` stands for anything. */
function pathMatcher(hidden: string): (path: string) => boolean {
    const patterns = hidden
        .split(/[\s,]+/)
        .filter((pattern) => pattern !== '')
        .map((pattern) => {
            const path = /^[/*]/.test(pattern) ? pattern : `/${pattern}`;
            const parts = path.split(/\*+/).map((part) => part.replace(/[.+?^${}()|[\]\\]/g, '\\$&'));
            return new RegExp(`^${parts.join('.*')}$`, 'i');
        });
    return (path) => patterns.some((pattern) => pattern.test(path));
}

/** The values to pick from, sorted, keeping the picked one when no request has it any more. */
function choices(values: (string | undefined)[], picked: string): string[] {
    return [...new Set([...values, picked])].filter((value): value is string => !!value).sort();
}

const SELECT =
    'h-10 w-full rounded-lg border border-zinc-200 bg-white px-3 text-base shadow-xs outline-none focus-visible:ring-2 focus-visible:ring-ring md:text-sm dark:border-white/10 dark:bg-white/10';

/** Which part of the log the page read, such as "The last 256 KB of php-fpm.log (3 MB)". */
function whatWasRead(props: Props): string {
    if (props.log === 'journal') {
        return props.is_whole ? 'Everything the journal still has' : `The last ${props.lines.toLocaleString()} lines`;
    }
    const [name, size] = props.log === 'file' ? [props.file.name, props.file.size] : ['the access log', props.log_size];
    if (props.is_whole) {
        return props.log === 'file' ? `The whole of ${name}` : 'The whole access log';
    }
    return `The last ${formatBytes(props.bytes)} of ${name} (${formatBytes(size ?? 0)})`;
}

export default function Logs(props: Props) {
    const { site, files, entries, is_whole } = props;
    const isPhp = site.kind === 'php';
    const [shown, setShown] = useState<Shown>('all');
    const [search, setSearch] = useState('');

    const [hiddenPaths, setHiddenPaths] = useState(() =>
        typeof window === 'undefined' ? '' : (window.localStorage.getItem(HIDDEN_PATHS_KEY) ?? ''),
    );
    const [method, setMethod] = useState('');
    const [host, setHost] = useState('');

    const hidePaths = (value: string) => {
        setHiddenPaths(value);
        window.localStorage.setItem(HIDDEN_PATHS_KEY, value);
    };

    const methods = useMemo(
        () =>
            choices(
                (entries ?? []).map((entry) => entry.request?.method),
                method,
            ),
        [entries, method],
    );
    const hosts = useMemo(
        () =>
            choices(
                (entries ?? []).map((entry) => entry.request?.host),
                host,
            ),
        [entries, host],
    );

    const matching = useMemo(() => {
        const needle = search.trim().toLowerCase();
        const isHidden = pathMatcher(hiddenPaths);
        return (entries ?? []).filter(
            (entry) =>
                isShown(entry, shown) &&
                (needle === '' || entry.text.toLowerCase().includes(needle)) &&
                (!entry.request ||
                    (!isHidden(entry.request.path) &&
                        (method === '' || entry.request.method === method) &&
                        (host === '' || entry.request.host === host))),
        );
    }, [entries, shown, search, hiddenPaths, method, host]);

    /** The query that shows a log. A log file's comes from its name; a Rust Site opens on its journal. */
    const queryFor = (log: Log, file?: string): { log?: Log; file?: string } => {
        if (log === 'file') {
            return { file };
        }
        return log === 'journal' && !isPhp ? {} : { log };
    };

    const read = (query: { lines?: number; bytes?: number }) =>
        router.get(
            `/sites/${site.name}/logs`,
            { ...queryFor(props.log, props.log === 'file' ? props.file.name : undefined), ...query },
            {
                preserveScroll: true,
                preserveState: true,
            },
        );

    /** The picker's values: the journal, the requests, or a file as `file:NAME`. */
    const picked = props.log === 'file' ? `file:${props.file.name}` : props.log;
    const pick = (value: string) =>
        router.get(
            `/sites/${site.name}/logs`,
            value.startsWith('file:') ? queryFor('file', value.slice('file:'.length)) : queryFor(value as Log),
            { preserveScroll: true },
        );

    const isRequests = props.log === 'requests';

    return (
        <AppLayout
            title="Logs"
            description={
                <>
                    <TextLink href={`/sites/${site.name}`}>{site.name}</TextLink>
                    {isPhp
                        ? " · What the Site's app and PHP wrote to its log files, what its service, queue worker and scheduler printed, or every request its web server (Caddy) answered, newest first."
                        : " · What the Site's app wrote while it ran and what systemd did to start and stop it, or every request its web server (Caddy) answered, newest first."}
                </>
            }
        >
            <div className="flex flex-wrap items-end gap-3">
                <div className={isPhp ? 'w-full space-y-2 sm:w-72' : 'w-full space-y-2 sm:w-56'}>
                    <Label htmlFor="log">Log</Label>
                    <select id="log" value={picked} onChange={(event) => pick(event.target.value)} className={SELECT}>
                        {files?.map((file) => (
                            <option key={file.name} value={`file:${file.name}`}>
                                {file.name} ({formatBytes(file.size)})
                            </option>
                        ))}
                        <option value="journal">{isPhp ? 'Service, worker and scheduler' : 'App and service'}</option>
                        <option value="requests">Web requests (Caddy)</option>
                    </select>
                </div>
                <div className="w-full space-y-2 sm:w-48">
                    <Label htmlFor="shown">Show</Label>
                    <select
                        id="shown"
                        value={shown}
                        onChange={(event) => setShown(event.target.value as Shown)}
                        className={SELECT}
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

            {isRequests && (
                <div className="flex flex-wrap items-end gap-3">
                    <div className="w-full space-y-2 sm:w-72">
                        <Label htmlFor="hidden-paths">Hide paths</Label>
                        <Input
                            id="hidden-paths"
                            value={hiddenPaths}
                            onChange={(event) => hidePaths(event.target.value)}
                            placeholder="/up, /build/*"
                            autoComplete="off"
                            autoCapitalize="none"
                            spellCheck={false}
                        />
                    </div>
                    <div className="w-full space-y-2 sm:w-48">
                        <Label htmlFor="method">Method</Label>
                        <select
                            id="method"
                            value={method}
                            onChange={(event) => setMethod(event.target.value)}
                            className={SELECT}
                        >
                            <option value="">Any</option>
                            {methods.map((name) => (
                                <option key={name}>{name}</option>
                            ))}
                        </select>
                    </div>
                    {hosts.length > 1 && (
                        <div className="w-full space-y-2 sm:w-64">
                            <Label htmlFor="host">Domain</Label>
                            <select
                                id="host"
                                value={host}
                                onChange={(event) => setHost(event.target.value)}
                                className={SELECT}
                            >
                                <option value="">Any</option>
                                {hosts.map((name) => (
                                    <option key={name}>{name}</option>
                                ))}
                            </select>
                        </div>
                    )}
                </div>
            )}

            {isPhp && files?.length === 0 && (
                <Text>
                    There are no log files yet. Laravel makes one the first time the app logs something. A new PHP Site
                    logs warnings and errors (LOG_LEVEL=warning in its .env), in one file per day.
                </Text>
            )}

            {files === null && (
                <Callout variant="warning" icon={<TriangleAlert />} heading="The Site's log files couldn't be listed">
                    The server didn't say which log files the Site has, so errors its app logged may be missing here.
                    Refresh to try again.
                </Callout>
            )}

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
                        {whatWasRead(props)}: {entries.length.toLocaleString()}{' '}
                        {entries.length === 1 ? 'entry' : 'entries'}
                        {matching.length !== entries.length && `, ${matching.length.toLocaleString()} shown`}.
                        {props.log === 'file' &&
                            props.file.modified_at &&
                            ` Last written ${timeAgo(props.file.modified_at)}.`}
                    </Text>

                    <div className="space-y-2">
                        {matching.length === 0 ? (
                            <Text>
                                {entries.length > 0
                                    ? 'No entries match.'
                                    : isRequests
                                      ? "Caddy hasn't logged a request for this Site yet."
                                      : props.log === 'file'
                                        ? 'Nothing in this part of the file.'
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
                            <Text>Showing the newest {MAX_ENTRIES}. Use the filters or search to narrow it down.</Text>
                        )}
                    </div>

                    {!is_whole &&
                        (props.log !== 'journal' ? (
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
                                    This is as far back as the page reads ({formatBytes(props.max_bytes)}). Earlier{' '}
                                    {isRequests
                                        ? 'requests are still in the access log on the server.'
                                        : 'entries are still in the file on the server.'}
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
