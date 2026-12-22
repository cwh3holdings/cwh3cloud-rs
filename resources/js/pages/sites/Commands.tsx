import { router, useForm } from '@inertiajs/react';
import { Search } from 'lucide-react';
import { type RefObject, useEffect, useLayoutEffect, useMemo, useRef, useState } from 'react';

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

type HelpOption = {
    flag: string;
    short: string | null;
    value: string | null;
    repeatable: boolean;
    description: string;
    default: string | null;
    possible_values: string[];
};

type CommandHelp = {
    usage: string;
    arguments: { name: string; required: boolean; description: string }[];
    options: HelpOption[];
};

type Props = {
    site: { name: string; kind: 'rust' | 'php' };
    history: SiteCommand[];
    is_busy: boolean;
    listed: boolean;
    available: CommandGroup[] | null;
    command_help?: { name: string; help: CommandHelp | null } | null;
};

/** Escapes text for use inside a regular expression. */
function escaped(text: string): string {
    return text.replace(/[.*+?^${}()|[\]\\]/g, '\\$&');
}

/** Whether `line` already has the word `word`, such as `--force`. */
function hasWord(line: string, word: string): boolean {
    return new RegExp(`(^|\\s)${escaped(word)}(?=\\s|$)`).test(line);
}

/** A placeholder for a required argument, such as `<NAME>`, which the box asks to be replaced. */
const PLACEHOLDER = /<[^<>\s]+>/g;

/** The start of a line for `command`: its name and a placeholder for each required argument. */
function commandStart(command: string, help: CommandHelp | null | undefined): string {
    const required = (help?.arguments ?? []).filter((argument) => argument.required).map((argument) => argument.name);
    return [command, ...required].join(' ');
}

/**
 * The command line with `option` added for `command`: a switch is added, or taken out when it is
 * already there; an option that takes a value is added as `--name=`, ready for its value, or as
 * `--name=value` in place of any value it had. A line for another command starts again with `command`
 * and its required arguments.
 */
function withOption(line: string, command: string, help: CommandHelp, option: HelpOption, value?: string): string {
    const trimmed = line.trim();
    const base = trimmed.split(/\s+/)[0] === command ? trimmed : commandStart(command, help);

    if (option.value === null) {
        if (!option.repeatable && hasWord(base, option.flag)) {
            return `${base.replace(new RegExp(`\\s${escaped(option.flag)}(?=\\s|$)`, 'g'), '')} `;
        }
        return `${base} ${option.flag} `;
    }

    const existing = new RegExp(`(^|\\s)${escaped(option.flag)}=\\S*`);
    if (value === undefined && !option.repeatable && existing.test(base)) {
        return base;
    }
    const word = `${option.flag}=${value ?? ''}`;
    if (value !== undefined && !option.repeatable && existing.test(base)) {
        return `${base.replace(existing, `$1${word}`)} `;
    }
    return value === undefined ? `${base} ${word}` : `${base} ${word} `;
}

function Options({
    command,
    help,
    line,
    onChange,
}: {
    command: string;
    help: CommandHelp;
    line: string;
    onChange: (line: string) => void;
}) {
    const inUse = (option: HelpOption) =>
        line.trim().split(/\s+/)[0] === command &&
        (option.value === null ? hasWord(line, option.flag) : new RegExp(`(^|\\s)${escaped(option.flag)}=`).test(line));

    return (
        <div className="mb-2 ms-4 space-y-3 border-s border-zinc-200 py-1 ps-3 text-xs dark:border-zinc-700">
            {help.usage !== '' && <div className="font-mono text-zinc-600 dark:text-zinc-300">{help.usage}</div>}
            {help.arguments.length > 0 && (
                <dl className="grid grid-cols-[auto_1fr] gap-x-3 gap-y-0.5">
                    {help.arguments.map((argument) => (
                        <div key={argument.name} className="contents">
                            <dt className="font-mono text-zinc-800 dark:text-white">{argument.name}</dt>
                            <dd className="text-zinc-500 dark:text-zinc-400">
                                {argument.description}
                                {argument.required ? ' (required)' : ''}
                            </dd>
                        </div>
                    ))}
                </dl>
            )}
            {help.options.length > 0 && (
                <div className="space-y-1">
                    <Text className="text-xs">
                        Click an option to add it to the command. Click a switch again to take it out.
                    </Text>
                    <ul className="space-y-0.5">
                        {help.options.map((option) => (
                            <li key={option.flag} className="flex flex-wrap items-baseline gap-x-3 gap-y-1">
                                <button
                                    type="button"
                                    onClick={() => onChange(withOption(line, command, help, option))}
                                    aria-pressed={inUse(option)}
                                    className="rounded px-1.5 py-0.5 font-mono text-zinc-800 hover:bg-zinc-100 aria-pressed:bg-zinc-200 dark:text-white dark:hover:bg-zinc-800 dark:aria-pressed:bg-zinc-700"
                                >
                                    {option.short !== null ? `${option.short}, ` : ''}
                                    {option.flag}
                                    {option.value !== null ? `=<${option.value}>` : ''}
                                    {option.repeatable ? '…' : ''}
                                </button>
                                <span className="text-zinc-500 dark:text-zinc-400">
                                    {option.description}
                                    {option.default !== null ? ` (default: ${option.default})` : ''}
                                </span>
                                {option.possible_values.length > 0 && (
                                    <span className="flex flex-wrap gap-1">
                                        {option.possible_values.map((value) => (
                                            <button
                                                key={value}
                                                type="button"
                                                onClick={() => onChange(withOption(line, command, help, option, value))}
                                                aria-pressed={hasWord(line, `${option.flag}=${value}`)}
                                                className="rounded border border-zinc-200 px-1.5 font-mono hover:bg-zinc-100 aria-pressed:bg-zinc-200 dark:border-zinc-700 dark:hover:bg-zinc-800 dark:aria-pressed:bg-zinc-700"
                                            >
                                                {value}
                                            </button>
                                        ))}
                                    </span>
                                )}
                            </li>
                        ))}
                    </ul>
                </div>
            )}
        </div>
    );
}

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
    line,
    onChange,
}: Pick<Props, 'listed' | 'available'> & { line: string; onChange: (line: string) => void }) {
    const [filter, setFilter] = useState('');
    const [loading, setLoading] = useState(false);
    const [open, setOpen] = useState<Record<string, boolean>>({});
    // Each command's help once loaded, or null when it couldn't be read.
    const [helps, setHelps] = useState<Record<string, CommandHelp | null>>({});

    // The box's line now, for a help that arrives after the person typed on.
    const latestLine = useRef(line);
    latestLine.current = line;

    /** Loads a command's help once, then calls `then` with it. */
    const loadHelp = (name: string, then?: (help: CommandHelp | null) => void) => {
        if (name in helps) {
            then?.(helps[name]);
            return;
        }
        const done = (help: CommandHelp | null) => {
            setHelps((current) => ({ ...current, [name]: help }));
            then?.(help);
        };
        router.reload({
            data: { list: true, help: name },
            only: ['command_help'],
            onSuccess: (page) => {
                const loaded = (page.props as Partial<Props>).command_help;
                done(loaded?.name === name ? loaded.help : null);
            },
            onError: () => done(null),
        });
    };

    const toggle = (name: string) => {
        setOpen((current) => ({ ...current, [name]: !current[name] }));
        loadHelp(name);
    };

    /** Starts the box with the command, then adds its required arguments once its help is in. */
    const pick = (name: string) => {
        if (name in helps) {
            onChange(`${commandStart(name, helps[name])} `);
            return;
        }
        onChange(`${name} `);
        loadHelp(name, (help) => {
            const start = commandStart(name, help);
            if (start !== name && latestLine.current.trim() === name) {
                onChange(`${start} `);
            }
        });
    };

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
            <Text>Click one to put it in the box, or open its options to add them.</Text>
            {groups.map((group) => (
                <div key={group.namespace} className="space-y-1">
                    <p className="text-sm font-medium">{group.namespace === '' ? 'General' : group.namespace}</p>
                    <ul className="divide-y divide-zinc-200 rounded-xl border border-zinc-200 dark:divide-zinc-700 dark:border-zinc-700">
                        {group.commands.map((command) => (
                            <li key={command.name}>
                                <div className="flex items-start">
                                    <button
                                        type="button"
                                        onClick={() => pick(command.name)}
                                        className="flex min-w-0 flex-1 flex-wrap items-baseline gap-x-3 px-4 py-2 text-left hover:bg-zinc-50 dark:hover:bg-zinc-700/50"
                                    >
                                        <span className="font-mono text-sm">{command.name}</span>
                                        <span className="text-sm text-zinc-500 dark:text-zinc-400">
                                            {command.description}
                                        </span>
                                    </button>
                                    <button
                                        type="button"
                                        onClick={() => toggle(command.name)}
                                        aria-expanded={open[command.name] ?? false}
                                        className="shrink-0 px-4 py-2 text-xs text-zinc-500 hover:bg-zinc-50 dark:text-zinc-400 dark:hover:bg-zinc-700/50"
                                    >
                                        {open[command.name] ? 'Hide options' : 'Options'}
                                    </button>
                                </div>
                                {open[command.name] &&
                                    (!(command.name in helps) ? (
                                        <Text className="mb-2 ms-4 text-xs">Loading…</Text>
                                    ) : helps[command.name] === null ? (
                                        <Text className="mb-2 ms-4 text-xs">The options couldn't be read.</Text>
                                    ) : (
                                        <Options
                                            command={command.name}
                                            help={helps[command.name] as CommandHelp}
                                            line={line}
                                            onChange={onChange}
                                        />
                                    ))}
                            </li>
                        ))}
                    </ul>
                </div>
            ))}
        </div>
    );
}

export default function Commands({ site, history, is_busy, listed, available }: Props) {
    const isPhp = site.kind === 'php';
    const form = useForm({ command: '' });
    const box: RefObject<HTMLInputElement | null> = useRef(null);

    /** Selects the first placeholder from `from` on, or the first one at all, so typing replaces it. */
    const selectPlaceholder = (line: string, from: number): boolean => {
        const placeholders = [...line.matchAll(PLACEHOLDER)];
        const next = placeholders.find((match) => match.index >= from) ?? placeholders[0];
        if (next === undefined) {
            return false;
        }
        box.current?.setSelectionRange(next.index, next.index + next[0].length);
        return true;
    };

    /**
     * Puts `line` in the box with its first required argument's placeholder selected, so typing
     * replaces it, or else the cursor at its end, ready for a value or the next argument.
     */
    const putInBox = (line: string) => {
        if (line === form.data.command) {
            box.current?.focus();
            return;
        }
        placeCursor.current = true;
        form.setData('command', line);
    };

    // Set by putInBox, so the cursor is placed once the box shows the new line, and not before.
    const placeCursor = useRef(false);
    useLayoutEffect(() => {
        if (!placeCursor.current) {
            return;
        }
        placeCursor.current = false;
        const line = form.data.command;
        box.current?.focus();
        if (!selectPlaceholder(line, 0)) {
            box.current?.setSelectionRange(line.length, line.length);
        }
    }, [form.data.command]);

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
                    {isPhp
                        ? " · Runs an artisan command in the Site's live Deployment, as the Site's own Linux user."
                        : " · Runs one of the Site's console commands in its live Deployment, as the Site's own Linux user."}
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
                <div className="flex items-center gap-2">
                    {isPhp && <span className="shrink-0 font-mono text-sm text-zinc-500">php artisan</span>}
                    <Input
                        ref={box}
                        value={form.data.command}
                        onChange={(event) => form.setData('command', event.target.value)}
                        onKeyDown={(event) => {
                            // Tab moves to the next required argument still to fill in.
                            const plainTab =
                                event.key === 'Tab' &&
                                !event.shiftKey &&
                                !event.altKey &&
                                !event.ctrlKey &&
                                !event.metaKey;
                            const target = event.currentTarget;
                            if (plainTab && selectPlaceholder(target.value, target.selectionEnd ?? 0)) {
                                event.preventDefault();
                            }
                        }}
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
                    A command's required arguments are put in as placeholders, such as &lt;NAME&gt;. Type over each one,
                    and press Tab to go to the next.
                </Text>
                <Text>
                    A command can't ask questions here, so give it everything as arguments or options.{' '}
                    {isPhp && 'It runs with --no-interaction and may use 512 MB of memory. '}It is stopped after 10
                    minutes.
                </Text>
                <Text>
                    Commands and their output are kept below, so don't type passwords or keys into them. Have the
                    command make a password and print it instead.
                </Text>
            </form>

            <div className="space-y-3">
                <SectionHeader title="Available commands" />
                <Available listed={listed} available={available} line={form.data.command} onChange={putInBox} />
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
