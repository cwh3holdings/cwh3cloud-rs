import { router } from '@inertiajs/react';
import { useEffect } from 'react';

import { AppLayout } from '@/components/layouts';
import { HistoryChart, Legend, RangeButtons, type Recording, RecordingAlert } from '@/components/server-history';
import { Heading, panel, SectionHeader, Text, TextLink } from '@/components/typography';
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

const REFRESH_MS = 60_000;

type Props = {
    range: string;
    cpus: number;
    recording: Recording;
    latest: Sample | null;
    slices: Slice[];
};

function Stat({ label, value, hint }: { label: string; value: string; hint: string }) {
    return (
        <div className={cn(panel, 'space-y-1')}>
            <Text>{label}</Text>
            <Heading>{value}</Heading>
            <Text>{hint}</Text>
        </div>
    );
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

            <RangeButtons href="/server/cpu" range={range} />

            <RecordingAlert kind="cpu" recording={recording} hasHistory={hasHistory} />

            {hasHistory && (
                <>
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
                        <HistoryChart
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
                        <HistoryChart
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
