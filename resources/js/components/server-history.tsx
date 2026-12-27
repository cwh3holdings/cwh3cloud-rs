import { Link } from '@inertiajs/react';
import type { ReactNode } from 'react';

import { ServerUpdateFix } from '@/components/server-update';
import { Alert, AlertDescription, AlertTitle } from '@/components/ui/alert';
import { Button } from '@/components/ui/button';
import { cn } from '@/lib/utils';

/** What the server records every minute, as its units and history file are named. */
type Kind = 'cpu' | 'memory';

const NAMES: Record<Kind, string> = { cpu: 'CPU', memory: 'memory' };

export type Recording = {
    state: 'recording' | 'not_installed' | 'stopped' | 'failing' | 'unreadable' | 'waiting' | 'unknown';
    last_sample: string | null;
    exit_code: number | null;
};

const RANGES: [string, string][] = [
    ['6h', '6 hours'],
    ['24h', '24 hours'],
    ['3d', '3 days'],
    ['7d', '7 days'],
];

const WIDTH = 720;
const HEIGHT = 160;

/** The slices as SVG path segments, broken where a slice has no samples. */
function path<Slice>(slices: (Slice | null)[], value: (slice: Slice) => number, top: number): string {
    const step = WIDTH / slices.length;
    let d = '';
    let drawing = false;
    slices.forEach((slice, index) => {
        if (slice === null) {
            drawing = false;
            return;
        }
        const x = (index + 0.5) * step;
        const y = HEIGHT - (Math.min(value(slice), top) / top) * HEIGHT;
        d += `${drawing ? 'L' : 'M'}${x.toFixed(1)},${y.toFixed(1)} `;
        drawing = true;
    });

    return d.trim();
}

/** Lines over time, from 0 to `top`. */
export function HistoryChart<Slice>({
    slices,
    top,
    lines,
    guide,
}: {
    slices: (Slice | null)[];
    top: number;
    lines: { value: (slice: Slice) => number; className: string }[];
    guide?: number;
}) {
    return (
        <svg viewBox={`0 0 ${WIDTH} ${HEIGHT}`} preserveAspectRatio="none" className="h-40 w-full" role="img">
            {[0.25, 0.5, 0.75].map((fraction) => (
                <line
                    key={fraction}
                    x1={0}
                    x2={WIDTH}
                    y1={HEIGHT * fraction}
                    y2={HEIGHT * fraction}
                    className="stroke-zinc-200 dark:stroke-zinc-700"
                    vectorEffect="non-scaling-stroke"
                />
            ))}
            {guide !== undefined && guide < top && (
                <line
                    x1={0}
                    x2={WIDTH}
                    y1={HEIGHT - (guide / top) * HEIGHT}
                    y2={HEIGHT - (guide / top) * HEIGHT}
                    className="stroke-red-400"
                    strokeDasharray="4 4"
                    vectorEffect="non-scaling-stroke"
                />
            )}
            {lines.map((line, index) => (
                <path
                    key={index}
                    d={path(slices, line.value, top)}
                    fill="none"
                    strokeWidth={1.5}
                    className={line.className}
                    vectorEffect="non-scaling-stroke"
                />
            ))}
        </svg>
    );
}

export function Legend({ items }: { items: [string, string][] }) {
    return (
        <div className="flex flex-wrap gap-4">
            {items.map(([label, color]) => (
                <span key={label} className="flex items-center gap-1.5 text-sm text-zinc-500 dark:text-zinc-400">
                    <span className={cn('h-0.5 w-4 rounded-full', color)} />
                    {label}
                </span>
            ))}
        </div>
    );
}

/** Links to the ranges the page at `href` offers. */
export function RangeButtons({ href, range }: { href: string; range: string }) {
    return (
        <div className="flex flex-wrap gap-2">
            {RANGES.map(([key, label]) => (
                <Button key={key} variant={key === range ? 'default' : 'outline'} size="sm" asChild>
                    <Link href={`${href}?range=${key}`} preserveScroll>
                        {label}
                    </Link>
                </Button>
            ))}
        </div>
    );
}

/** Why the server isn't recording, as systemd and the history file tell it. */
function notRecordingReason({ state, exit_code }: Recording, kind: Kind): ReactNode {
    const name = NAMES[kind];
    switch (state) {
        case 'not_installed':
            return (
                <>
                    The server doesn't have the every-minute {name} timer yet. <ServerUpdateFix />
                </>
            );
        case 'stopped':
            return (
                <>
                    The every-minute {name} timer isn't running. <ServerUpdateFix />
                </>
            );
        case 'failing':
            return `The every-minute ${name} sample fails${exit_code !== null ? ` (exit code ${exit_code})` : ''}. See journalctl -u cwh3-${kind}-history on the Shared Server.`;
        case 'unreadable':
            return `The server records it, but the Console can't read /var/lib/cwh3/${kind}-history.`;
        case 'waiting':
            return `The every-minute ${name} timer runs, but no sample has been saved in the last few minutes.`;
        default:
            return "The Console couldn't ask systemd whether the server records it.";
    }
}

/** Says why there is no history, or why it stopped. Nothing while it is being recorded. */
export function RecordingAlert({
    kind,
    recording,
    hasHistory,
}: {
    kind: Kind;
    recording: Recording;
    hasHistory: boolean;
}) {
    if (hasHistory && recording.state === 'recording') {
        return null;
    }
    const name = kind === 'cpu' ? 'CPU history' : 'Memory history';

    return (
        <Alert>
            <AlertTitle>{hasHistory ? `${name} has stopped` : `No ${NAMES[kind]} history yet`}</AlertTitle>
            <AlertDescription>
                {recording.state === 'recording'
                    ? 'The server records it every minute, so it shows here shortly.'
                    : notRecordingReason(recording, kind)}
            </AlertDescription>
        </Alert>
    );
}
