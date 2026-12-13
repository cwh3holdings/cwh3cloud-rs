import { router, useForm } from '@inertiajs/react';
import { Search } from 'lucide-react';
import { useEffect, useMemo, useState } from 'react';

import { AppLayout } from '@/components/layouts';
import { SectionHeader, Text, TextLink } from '@/components/typography';
import { Badge } from '@/components/ui/badge';
import { Button } from '@/components/ui/button';
import { Input } from '@/components/ui/input';
import { timeAgo } from '@/lib/time';

type Status = 'queued' | 'running' | 'succeeded' | 'failed';

type SiteCommand = {
    id: number;
    command: string;
    status: Status;
    output: string | null;
    exit_code: number | null;
    created_at: string;
};

type CommandGroup = {
    namespace: string;
    commands: { name: string; description: string }[];
};

type Props = {
    site: { name: string };
    history: SiteCommand[];
    is_busy: boolean;
    listed: boolean;
    available: CommandGroup[] | null;
};

const STATUS_COLORS = {
    queued: 'zinc',
    running: 'blue',
    succeeded: 'green',
    failed: 'red',
} as const;

function statusLabel(status: Status): string {
    return status.charAt(0).toUpperCase() + status.slice(1);
}

function Available({
    listed,
    available,
    onPick,
}: Pick<Props, 'listed' | 'available'> & { onPick: (name: string) => void }) {
    const [filter, setFilter] = useState('');
    const [loading, setLoading] = useState(false);

    const groups = useMemo(() => {
        const needle = filter.trim().toLowerCase();
        return (available ?? [])
            .map((group) => ({
                ...group,
                commands: group.commands.filter(
                    (command) =>
                        needle === '' ||
                        command.name.includes(needle) ||
                        command.description.toLowerCase().includes(needle),
                ),
            }))
            .filter((group) => group.commands.length > 0);
    }, [available, filter]);

    if (!listed) {
        return (
            <Button
                variant="outline"
                disabled={loading}
                onClick={() =>
                    router.reload({
                        data: { list: true },
                        only: ['listed', 'available'],
                        onStart: () => setLoading(true),
                        onFinish: () => setLoading(false),
                    })
                }
            >
                {loading ? 'Loading…' : 'Show the available commands'}
            </Button>
        );
    }

    if (available === null) {
        return <Text>The commands couldn't be listed. The Site needs a live Deployment.</Text>;
    }

    return (
        <div className="space-y-4">
            <div className="relative w-full sm:w-64">
                <Search className="pointer-events-none absolute top-3 left-3 size-4 text-zinc-400" />
                <Input
                    value={filter}
                    onChange={(event) => setFilter(event.target.value)}
                    placeholder="Filter"
                    aria-label="Filter the commands"
                    autoComplete="off"
                    className="ps-9"
                />
            </div>
            <Text>Click one to put it in the box.</Text>
            {groups.map((group) => (
                <div key={group.namespace} className="space-y-1">
                    <p className="text-sm font-medium">{group.namespace === '' ? 'General' : group.namespace}</p>
                    <ul className="divide-y divide-zinc-200 rounded-xl border border-zinc-200 dark:divide-zinc-700 dark:border-zinc-700">
                        {group.commands.map((command) => (
                            <li key={command.name}>
                                <button
                                    type="button"
                                    onClick={() => onPick(command.name)}
                                    className="flex w-full flex-wrap items-baseline gap-x-3 px-4 py-2 text-left hover:bg-zinc-50 dark:hover:bg-zinc-700/50"
                                >
                                    <span className="font-mono text-sm">{command.name}</span>
                                    <span className="text-sm text-zinc-500 dark:text-zinc-400">
                                        {command.description}
                                    </span>
                                </button>
                            </li>
                        ))}
                    </ul>
                </div>
            ))}
        </div>
    );
}

export default function Commands({ site, history, is_busy, listed, available }: Props) {
    const form = useForm({ command: '' });

    useEffect(() => {
        if (!is_busy) {
            return;
        }
        const timer = window.setInterval(() => router.reload({ only: ['history', 'is_busy'] }), 2000);
        return () => window.clearInterval(timer);
    }, [is_busy]);

    const run = () =>
        form.post(`/sites/${site.name}/commands`, {
            preserveScroll: true,
            preserveState: true,
            onSuccess: () => form.reset(),
        });

    return (
        <AppLayout
            title="Commands"
            description={
                <>
                    <TextLink href={`/sites/${site.name}`}>{site.name}</TextLink>
                    {" · Runs one of the Site's console commands in its live Deployment, as the Site's own Linux user."}
                </>
            }
        >
            <form
                className="space-y-3"
                onSubmit={(event) => {
                    event.preventDefault();
                    run();
                }}
            >
                <div className="flex gap-2">
                    <Input
                        value={form.data.command}
                        onChange={(event) => form.setData('command', event.target.value)}
                        placeholder="migrate:status"
                        aria-label="Command"
                        aria-invalid={form.errors.command ? true : undefined}
                        autoComplete="off"
                        spellCheck={false}
                        className="font-mono"
                    />
                    <Button type="submit" disabled={form.processing}>
                        Run
                    </Button>
                </div>
                {form.errors.command && <p className="text-sm text-destructive">{form.errors.command}</p>}
                <Text>
                    A command can't ask questions here, so give it everything as arguments or options. It is stopped
                    after 10 minutes.
                </Text>
                <Text>
                    Commands and their output are kept below, so don't type passwords or keys into them. Have the
                    command make a password and print it instead.
                </Text>
            </form>

            <div className="space-y-3">
                <SectionHeader title="Available commands" />
                <Available
                    listed={listed}
                    available={available}
                    onPick={(name) => form.setData('command', `${name} `)}
                />
            </div>

            <div className="space-y-3">
                <SectionHeader title="History" />
                {history.length === 0 ? (
                    <Text>No commands run yet.</Text>
                ) : (
                    history.map((command) => (
                        <div key={command.id} className="rounded-xl border border-zinc-200 p-4 dark:border-zinc-700">
                            <div className="flex flex-wrap items-center gap-x-3 gap-y-1">
                                <Badge variant={STATUS_COLORS[command.status]}>{statusLabel(command.status)}</Badge>
                                <span className="min-w-0 flex-1 font-mono text-sm break-all">{command.command}</span>
                                {command.exit_code !== null && command.exit_code !== 0 && (
                                    <Text className="text-xs">Exit code {command.exit_code}</Text>
                                )}
                                <Text className="text-xs">{timeAgo(command.created_at)}</Text>
                                <Button
                                    variant="outline"
                                    size="sm"
                                    onClick={() => form.setData('command', command.command)}
                                >
                                    Use again
                                </Button>
                            </div>
                            <pre className="mt-4 max-h-96 overflow-auto rounded-lg bg-zinc-100 p-3 text-xs break-words whitespace-pre-wrap dark:bg-zinc-900">
                                {command.status === 'queued'
                                    ? 'Waiting for the queue worker…'
                                    : command.status === 'running'
                                      ? 'Running…'
                                      : command.output || 'No output.'}
                            </pre>
                        </div>
                    ))
                )}
            </div>
        </AppLayout>
    );
}
