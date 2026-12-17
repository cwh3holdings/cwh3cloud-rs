import { router, usePage } from '@inertiajs/react';
import { useState } from 'react';

import { AppLayout } from '@/components/layouts';
import { SectionHeader, Text, TextLink } from '@/components/typography';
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
import { formatBytes } from '@/lib/bytes';
import { timeAgo } from '@/lib/time';

type Backup = { name: string; taken_at: string; size: number; before_restore: boolean; in_s3: boolean };

type Props = {
    site: { name: string };
    backups: Backup[] | null;
    backups_in_s3: boolean | null;
};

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
                                `/sites/${site.name}/backups/restore`,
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

export default function Backups({ site, backups, backups_in_s3 }: Props) {
    const [running, setRunning] = useState(false);
    const [restoring, setRestoring] = useState<string | null>(null);
    const error = usePage().props.errors?.backup as string | undefined;

    return (
        <AppLayout
            title="Backups"
            description={
                <>
                    <TextLink href={`/sites/${site.name}`}>{site.name}</TextLink>
                    {' · Copies of the Site\u2019s database: one every night, and any taken here.'}
                </>
            }
            actions={
                <Button
                    disabled={running || restoring !== null}
                    onClick={() =>
                        router.post(
                            `/sites/${site.name}/backups`,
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
            }
        >
            <div className="space-y-3">
                <SectionHeader title="Backups" />
                {error && <p className="text-sm text-destructive">{error}</p>}
                {backups === null ? (
                    <Text>Couldn't list the backups from the Shared Server.</Text>
                ) : backups.length === 0 ? (
                    <Text>No backups yet. The first runs tonight at 03:00 UTC, or press Back up now.</Text>
                ) : (
                    <ul className="divide-y divide-zinc-200 rounded-xl border border-zinc-200 dark:divide-zinc-700 dark:border-zinc-700">
                        {backups.map((backup) => (
                            <li key={backup.name} className="flex items-center gap-3 px-4 py-2 text-sm">
                                <span title={backup.taken_at}>{timeAgo(backup.taken_at)}</span>
                                {backup.before_restore && <Badge variant="zinc">Taken before a restore</Badge>}
                                {backups_in_s3 && !backup.in_s3 && (
                                    <Badge variant="amber">Only on the Shared Server</Badge>
                                )}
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
                    {backups_in_s3
                        ? 'Every night at 03:00 UTC, to S3, where each is kept 30 days, so they survive losing the server. '
                        : "Every night at 03:00 UTC, the newest 7 kept, on the Shared Server itself, so they don't protect against losing the server. Run sudo cwh3-update on the server to send them to S3. "}
                    A restore loads the backup into a new database while the Site keeps running, then swaps them in a
                    moment and closes open connections.
                </Text>
            </div>
        </AppLayout>
    );
}
