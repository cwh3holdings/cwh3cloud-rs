import { router, usePage } from '@inertiajs/react';
import { Search } from 'lucide-react';
import { useMemo, useState } from 'react';

import { AppLayout } from '@/components/layouts';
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
import { Badge } from '@/components/ui/badge';
import { Button } from '@/components/ui/button';
import { Input } from '@/components/ui/input';
import { formatBytes } from '@/lib/bytes';
import { timeAgo } from '@/lib/time';

type Column = { name: string; type: string; nullable: boolean; primary: boolean };
type ForeignKey = { columns: string[]; foreign_table: string; foreign_columns: string[] };
type Table = { name: string; columns: Column[]; foreign_keys: ForeignKey[] };
type Backup = { name: string; taken_at: string; size: number; before_restore: boolean; in_s3: boolean };

type Props = {
    site: { name: string };
    info: { size: number | null; connections: number | null; backups_in_s3: boolean | null } | null;
    tables: Table[] | null;
    backups: Backup[] | null;
};

function summary(info: Props['info']): string {
    if (info === null) {
        return "couldn't read it from the Shared Server";
    }
    const parts = [];
    if (info.size !== null) {
        parts.push(formatBytes(info.size));
    }
    if (info.connections !== null) {
        parts.push(info.connections === 1 ? '1 connection' : `${info.connections} connections`);
    }

    return parts.join(' · ');
}

function RestoreButton({
    site,
    backup,
    disabled,
    onStart,
    onFinish,
}: {
    site: Props['site'];
    backup: Backup;
    disabled: boolean;
    onStart: () => void;
    onFinish: () => void;
}) {
    return (
        <AlertDialog>
            <AlertDialogTrigger asChild>
                <Button variant="outline" size="sm" disabled={disabled}>
                    Restore
                </Button>
            </AlertDialogTrigger>
            <AlertDialogContent>
                <AlertDialogHeader>
                    <AlertDialogTitle>
                        Replace the database with the backup from {timeAgo(backup.taken_at)}?
                    </AlertDialogTitle>
                    <AlertDialogDescription>
                        Rows and tables made since this backup are gone afterwards. The database is backed up as it is
                        first, so restoring that backup undoes this. The code isn't changed: if this backup is older
                        than a migration, deploy again or Revert too.
                    </AlertDialogDescription>
                </AlertDialogHeader>
                <AlertDialogFooter>
                    <AlertDialogCancel>Cancel</AlertDialogCancel>
                    <AlertDialogAction
                        onClick={() =>
                            router.post(
                                `/sites/${site.name}/database/restore`,
                                { backup: backup.name },
                                { preserveScroll: true, onStart, onFinish },
                            )
                        }
                    >
                        Restore
                    </AlertDialogAction>
                </AlertDialogFooter>
            </AlertDialogContent>
        </AlertDialog>
    );
}

function Backups({ site, backups, inS3 }: { site: Props['site']; backups: Backup[] | null; inS3: boolean | null }) {
    const [running, setRunning] = useState(false);
    const [restoring, setRestoring] = useState<string | null>(null);
    const error = usePage().props.errors?.backup as string | undefined;

    return (
        <div className="space-y-3">
            <SectionHeader title="Backups">
                <Button
                    variant="outline"
                    size="sm"
                    disabled={running || restoring !== null}
                    onClick={() =>
                        router.post(
                            `/sites/${site.name}/database/backups`,
                            {},
                            {
                                preserveScroll: true,
                                onStart: () => setRunning(true),
                                onFinish: () => setRunning(false),
                            },
                        )
                    }
                >
                    {running ? 'Backing up…' : 'Back up now'}
                </Button>
            </SectionHeader>
            {error && <p className="text-sm text-destructive">{error}</p>}
            {backups === null ? (
                <Text>Couldn't list the backups from the Shared Server.</Text>
            ) : backups.length === 0 ? (
                <Text>No backups yet. The first runs tonight at 03:00 UTC.</Text>
            ) : (
                <ul className="divide-y divide-zinc-200 rounded-xl border border-zinc-200 dark:divide-zinc-700 dark:border-zinc-700">
                    {backups.map((backup) => (
                        <li key={backup.name} className="flex items-center gap-3 px-4 py-2 text-sm">
                            <span title={backup.taken_at}>{timeAgo(backup.taken_at)}</span>
                            {backup.before_restore && <Badge variant="zinc">Taken before a restore</Badge>}
                            {inS3 && !backup.in_s3 && <Badge variant="amber">Only on the Shared Server</Badge>}
                            <span className="ms-auto text-zinc-500 tabular-nums dark:text-zinc-400">
                                {formatBytes(backup.size)}
                            </span>
                            {restoring === backup.name ? (
                                <span className="text-zinc-500 dark:text-zinc-400">Restoring…</span>
                            ) : (
                                <RestoreButton
                                    site={site}
                                    backup={backup}
                                    disabled={running || restoring !== null}
                                    onStart={() => setRestoring(backup.name)}
                                    onFinish={() => setRestoring(null)}
                                />
                            )}
                        </li>
                    ))}
                </ul>
            )}
            <Text className="text-xs">
                {inS3
                    ? 'Every night at 03:00 UTC, to S3, where each is kept 30 days, so they survive losing the server. '
                    : "Every night at 03:00 UTC, the newest 7 kept, on the Shared Server itself, so they don't protect against losing the server. Run sudo cwh3-update on the server to send them to S3. "}
                A restore loads the backup into a new database while the Site keeps running, then swaps them in a moment
                and closes open connections.
            </Text>
        </div>
    );
}

function TableCard({ table, referencedBy }: { table: Table; referencedBy: string[] }) {
    const foreign = new Map(
        table.foreign_keys
            .filter((key) => key.columns.length === 1)
            .map((key) => [key.columns[0], `${key.foreign_table}.${key.foreign_columns.join(', ')}`]),
    );

    return (
        <div className={`${panel} space-y-2`} id={`table-${table.name}`}>
            <h3 className="font-mono text-sm font-medium">{table.name}</h3>
            <ul className="space-y-1 text-xs">
                {table.columns.map((column) => (
                    <li key={column.name} className="flex flex-wrap items-center gap-2">
                        <span className="font-mono">{column.name}</span>
                        {column.primary && <Badge variant="amber">PK</Badge>}
                        {foreign.has(column.name) && (
                            <a href={`#table-${foreign.get(column.name)?.split('.')[0]}`}>
                                <Badge variant="blue">→ {foreign.get(column.name)}</Badge>
                            </a>
                        )}
                        <span className="ms-auto text-zinc-500 dark:text-zinc-400">
                            {column.type}
                            {column.nullable ? ', nullable' : ''}
                        </span>
                    </li>
                ))}
            </ul>
            {table.foreign_keys
                .filter((key) => key.columns.length > 1)
                .map((key) => (
                    <Text key={key.columns.join(',')} className="text-xs">
                        ({key.columns.join(', ')}) → {key.foreign_table} ({key.foreign_columns.join(', ')})
                    </Text>
                ))}
            {referencedBy.length > 0 && <Text className="text-xs">Referenced by {referencedBy.join(', ')}</Text>}
        </div>
    );
}

function Schema({ tables }: { tables: Table[] | null }) {
    const [filter, setFilter] = useState('');
    const referencedBy = useMemo(() => {
        const references = new Map<string, string[]>();
        for (const table of tables ?? []) {
            for (const key of table.foreign_keys) {
                references.set(key.foreign_table, [...(references.get(key.foreign_table) ?? []), table.name]);
            }
        }

        return references;
    }, [tables]);
    const shown = (tables ?? []).filter((table) => table.name.includes(filter.trim().toLowerCase()));

    return (
        <div className="space-y-3">
            <SectionHeader title="Tables">
                {tables !== null && tables.length > 0 && (
                    <div className="relative">
                        <Search className="absolute top-2.5 left-2.5 size-4 text-zinc-400" />
                        <Input
                            value={filter}
                            onChange={(event) => setFilter(event.target.value)}
                            placeholder="Filter tables"
                            className="h-9 w-48 ps-8"
                        />
                    </div>
                )}
            </SectionHeader>
            {tables === null ? (
                <Text>Couldn't read the tables from the Shared Server.</Text>
            ) : tables.length === 0 ? (
                <Text>The database has no tables yet. They appear after a Deployment runs its migrations.</Text>
            ) : (
                <>
                    <Text>
                        {tables.length === 1 ? '1 table' : `${tables.length} tables`}. Only their structure is shown,
                        never their rows.
                    </Text>
                    <div className="grid gap-3 md:grid-cols-2 xl:grid-cols-3">
                        {shown.map((table) => (
                            <TableCard
                                key={table.name}
                                table={table}
                                referencedBy={referencedBy.get(table.name) ?? []}
                            />
                        ))}
                    </div>
                </>
            )}
        </div>
    );
}

export default function Database({ site, info, tables, backups }: Props) {
    return (
        <AppLayout
            title="Database"
            description={
                <>
                    <TextLink href={`/sites/${site.name}`}>{site.name}</TextLink>
                    {' · '}
                    <span className="font-mono">{site.name}</span>
                    {` · ${summary(info)}`}
                </>
            }
        >
            <Backups site={site} backups={backups} inS3={info?.backups_in_s3 ?? null} />
            <Schema tables={tables} />
        </AppLayout>
    );
}
