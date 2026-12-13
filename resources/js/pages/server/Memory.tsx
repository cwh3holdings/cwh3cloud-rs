import { router } from '@inertiajs/react';
import { useEffect } from 'react';

import { AppLayout } from '@/components/layouts';
import { Heading, panel, SectionHeader, Text, TextLink } from '@/components/typography';
import { Alert, AlertDescription, AlertTitle } from '@/components/ui/alert';
import { formatBytes } from '@/lib/bytes';
import { cn } from '@/lib/utils';

type Overview = {
    total: number;
    available: number;
    in_use: number;
    programs: number;
    shared: number;
    kernel: number;
    cache: number;
    free: number;
    other: number;
    swap_total: number;
    swap_used: number;
};

type Service = {
    name: string;
    label: string | null;
    total: number;
    programs: number;
    shared: number;
    cache: number;
    kernel: number;
    swap: number | null;
};

type Props = {
    overview: Overview | null;
    services: Service[] | null;
};

const REFRESH_MS = 30_000;

/** The parts of memory, in the order and colors the bars use. */
const PARTS = [
    {
        key: 'programs',
        label: 'Programs',
        color: 'bg-blue-500',
        hint: "Memory programs asked for. It can't be freed without stopping them.",
    },
    { key: 'shared', label: 'Shared', color: 'bg-purple-500', hint: 'Shared between programs, mostly Postgres.' },
    { key: 'kernel', label: 'Kernel', color: 'bg-amber-500', hint: 'Used by Linux itself.' },
    {
        key: 'cache',
        label: 'Cache',
        color: 'bg-green-500',
        hint: 'Recently read files. Linux frees it whenever programs need more.',
    },
] as const;

type PartKey = (typeof PARTS)[number]['key'];

function SplitBar({ total, values }: { total: number; values: Record<PartKey, number> }) {
    return (
        <div className="flex h-3 overflow-hidden rounded-full bg-zinc-200 dark:bg-zinc-700">
            {PARTS.map((part) => (
                <div
                    key={part.key}
                    className={part.color}
                    style={{ width: `${total > 0 ? (values[part.key] / total) * 100 : 0}%` }}
                />
            ))}
        </div>
    );
}

function percent(part: number, whole: number): number {
    return whole > 0 ? Math.round((part / whole) * 100) : 0;
}

export default function Memory({ overview, services }: Props) {
    useEffect(() => {
        const timer = setInterval(() => router.reload({ only: ['overview', 'services'] }), REFRESH_MS);

        return () => clearInterval(timer);
    }, []);

    return (
        <AppLayout
            title="Memory"
            description={
                <>
                    <TextLink href="/">Shared Server</TextLink>
                    {' · What is using memory right now. This page refreshes every 30 seconds.'}
                </>
            }
        >
            {overview === null ? (
                <Alert variant="destructive">
                    <AlertTitle>Couldn't read the Shared Server's memory</AlertTitle>
                    <AlertDescription>The Console reads it from /proc/meminfo, which isn't there.</AlertDescription>
                </Alert>
            ) : (
                <section className="space-y-4">
                    <div className={cn(panel, 'space-y-4')}>
                        <div className="flex items-baseline justify-between gap-2">
                            <Heading>In use</Heading>
                            <Text>
                                {formatBytes(overview.in_use)} of {formatBytes(overview.total)} (
                                {percent(overview.in_use, overview.total)}%)
                            </Text>
                        </div>
                        <SplitBar total={overview.total} values={overview} />
                        <dl className="grid gap-3 sm:grid-cols-2">
                            {PARTS.map((part) => (
                                <div key={part.key} className="flex gap-2">
                                    <span className={cn('mt-1.5 size-2.5 shrink-0 rounded-full', part.color)} />
                                    <div>
                                        <dt className="text-sm font-medium">
                                            {part.label}: {formatBytes(overview[part.key])}
                                        </dt>
                                        <dd>
                                            <Text>{part.hint}</Text>
                                        </dd>
                                    </div>
                                </div>
                            ))}
                            <div className="flex gap-2">
                                <span className="mt-1.5 size-2.5 shrink-0 rounded-full bg-zinc-300 dark:bg-zinc-600" />
                                <div>
                                    <dt className="text-sm font-medium">Free: {formatBytes(overview.free)}</dt>
                                    <dd>
                                        <Text>Not used for anything yet.</Text>
                                    </dd>
                                </div>
                            </div>
                        </dl>
                        <Text>
                            {formatBytes(overview.available)} is available to programs, counting cache Linux can free.
                        </Text>
                    </div>

                    <div className={cn(panel, 'space-y-1')}>
                        <Heading>Swap</Heading>
                        <Text>
                            {overview.swap_total === 0
                                ? 'The Shared Server has no swap, so when memory runs out Linux stops the biggest program.'
                                : `${formatBytes(overview.swap_used)} of ${formatBytes(overview.swap_total)} in use. Memory moved to disk when RAM is short, which is much slower.`}
                        </Text>
                    </div>
                </section>
            )}

            <section className="space-y-4">
                <SectionHeader title="By service" />
                {services === null ? (
                    <Text>Linux isn't counting memory for each service on this server.</Text>
                ) : (
                    <ul className="space-y-3">
                        {services.map((service) => (
                            <li key={service.name} className={cn(panel, 'space-y-2')}>
                                <div className="flex items-baseline justify-between gap-2">
                                    <div className="min-w-0">
                                        <Heading className="truncate">{service.label ?? service.name}</Heading>
                                        {service.label && (
                                            <Text className="truncate font-mono text-xs">{service.name}</Text>
                                        )}
                                    </div>
                                    <Text className="shrink-0">{formatBytes(service.total)}</Text>
                                </div>
                                {overview && <SplitBar total={overview.total} values={service} />}
                                <Text>
                                    {PARTS.map((part) => `${part.label} ${formatBytes(service[part.key])}`).join(' · ')}
                                    {service.swap ? ` · Swap ${formatBytes(service.swap)}` : ''}
                                </Text>
                            </li>
                        ))}
                    </ul>
                )}
            </section>
        </AppLayout>
    );
}
