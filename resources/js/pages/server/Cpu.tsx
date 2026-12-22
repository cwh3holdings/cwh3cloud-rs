import { Link, router } from '@inertiajs/react';
import { type ReactNode, useEffect } from 'react';

import { AppLayout } from '@/components/layouts';
import { ServerUpdateFix } from '@/components/server-update';
import { Heading, panel, SectionHeader, Text, TextLink } from '@/components/typography';
import { Alert, AlertDescription, AlertTitle } from '@/components/ui/alert';
import { Button } from '@/components/ui/button';
import { cn } from '@/lib/utils';

type Sample = { at: number; used: number; steal: number; load: number };

type Slice = {
    at: number;
    used: number;
    used_average: number;
    steal: number;
    load: number;
    samples: number;
} | null;

type Recording = {
    state: 'recording' | 'not_installed' | 'stopped' | 'failing' | 'unreadable' | 'waiting' | 'unknown';
    last_sample: string | null;
    exit_code: number | null;
};

type Props = {
    range: string;
    cpus: number;
    recording: Recording;
    latest: Sample | null;
    slices: Slice[];
};

const RANGES: [string, string][] = [
    ['6h', '6 hours'],
    ['24h', '24 hours'],
    ['3d', '3 days'],
    ['7d', '7 days'],
];

const REFRESH_MS = 60_000;
const WIDTH = 720;
const HEIGHT = 160;

/** The slices as SVG path segments, broken where a slice has no samples. */
function path(slices: Slice[], value: (slice: NonNullable<Slice>) => number, top: number): string {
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

function Chart({
    slices,
    top,
    lines,
    guide,
}: {
    slices: Slice[];
    top: number;
    lines: { value: (slice: NonNullable<Slice>) => number; className: string }[];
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

function Legend({ items }: { items: [string, string][] }) {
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

function Stat({ label, value, hint }: { label: string; value: string; hint: string }) {
    return (
        <div className={cn(panel, 'space-y-1')}>
            <Text>{label}</Text>
            <Heading>{value}</Heading>
            <Text>{hint}</Text>
        </div>
    );
}

/** Why the server isn't recording, as systemd and the history file tell it. */
function notRecordingReason({ state, exit_code }: Recording): ReactNode {
    switch (state) {
        case 'not_installed':
            return (
                <>
                    The server doesn't have the every-minute CPU timer yet. <ServerUpdateFix />
                </>
            );
        case 'stopped':
            return (
                <>
                    The every-minute CPU timer isn't running. <ServerUpdateFix />
                </>
            );
        case 'failing':
            return `The every-minute CPU sample fails${exit_code !== null ? ` (exit code ${exit_code})` : ''}. See journalctl -u cwh3-cpu-history on the Shared Server.`;
        case 'unreadable':
            return "The server records it, but the Console can't read /var/lib/cwh3/cpu-history.";
        case 'waiting':
            return 'The every-minute CPU timer runs, but no sample has been saved in the last few minutes.';
        default:
            return "The Console couldn't ask systemd whether the server records it.";
    }
}

export default function Cpu({ range, cpus, recording, latest, slices }: Props) {
    const hasHistory = slices.some((slice) => slice !== null);
    const highestLoad = Math.max(cpus, ...slices.map((slice) => slice?.load ?? 0));
    const loadTop = Math.ceil(highestLoad * 1.1 * 2) / 2;

    useEffect(() => {
        const timer = setInterval(() => router.reload({ only: ['recording', 'latest', 'slices'] }), REFRESH_MS);

        return () => clearInterval(timer);
    }, []);

    return (
        <AppLayout
            title="CPU"
            description={
                <>
                    <TextLink href="/">Shared Server</TextLink>
                    {` · How busy the server's ${cpus} ${cpus === 1 ? 'CPU is' : 'CPUs are'}, measured every minute.`}
                </>
            }
        >
            <div className="grid gap-4 sm:grid-cols-3">
                <Stat
                    label="Used"
                    value={latest ? `${latest.used.toFixed(1)}%` : '—'}
                    hint="Share of CPU time spent running programs in the last minute."
                />
                <Stat
                    label="Steal"
                    value={latest ? `${latest.steal.toFixed(1)}%` : '—'}
                    hint="Time the cloud host gave these CPUs to other machines. High steal means a busy host."
                />
                <Stat
                    label="Load"
                    value={latest ? latest.load.toFixed(2) : '—'}
                    hint={`Programs running or waiting. Above ${cpus} means they wait for a CPU.`}
                />
            </div>

            <div className="flex flex-wrap gap-2">
                {RANGES.map(([key, label]) => (
                    <Button key={key} variant={key === range ? 'default' : 'outline'} size="sm" asChild>
                        <Link href={`/server/cpu?range=${key}`} preserveScroll>
                            {label}
                        </Link>
                    </Button>
                ))}
            </div>

            {!hasHistory ? (
                <Alert>
                    <AlertTitle>No CPU history yet</AlertTitle>
                    <AlertDescription>
                        {recording.state === 'recording'
                            ? 'The server records it every minute, so it shows here shortly.'
                            : notRecordingReason(recording)}
                    </AlertDescription>
                </Alert>
            ) : (
                <>
                    {recording.state !== 'recording' && (
                        <Alert>
                            <AlertTitle>CPU history has stopped</AlertTitle>
                            <AlertDescription>{notRecordingReason(recording)}</AlertDescription>
                        </Alert>
                    )}
                    <section className={cn(panel, 'space-y-3')}>
                        <SectionHeader title="Used">
                            <Legend
                                items={[
                                    ['Highest', 'bg-blue-500'],
                                    ['Average', 'bg-blue-300'],
                                    ['Steal', 'bg-amber-500'],
                                ]}
                            />
                        </SectionHeader>
                        <Chart
                            slices={slices}
                            top={100}
                            lines={[
                                { value: (slice) => slice.used_average, className: 'stroke-blue-300' },
                                { value: (slice) => slice.used, className: 'stroke-blue-500' },
                                { value: (slice) => slice.steal, className: 'stroke-amber-500' },
                            ]}
                        />
                        <Text>0 to 100%. Over long ranges each point is the highest minute in it.</Text>
                    </section>

                    <section className={cn(panel, 'space-y-3')}>
                        <SectionHeader title="Load">
                            <Legend
                                items={[
                                    ['Load', 'bg-purple-500'],
                                    [`${cpus} ${cpus === 1 ? 'CPU' : 'CPUs'}`, 'bg-red-400'],
                                ]}
                            />
                        </SectionHeader>
                        <Chart
                            slices={slices}
                            top={loadTop}
                            guide={cpus}
                            lines={[{ value: (slice) => slice.load, className: 'stroke-purple-500' }]}
                        />
                        <Text>0 to {loadTop}. Load above the dashed line means programs waited for a CPU.</Text>
                    </section>
                </>
            )}
        </AppLayout>
    );
}
