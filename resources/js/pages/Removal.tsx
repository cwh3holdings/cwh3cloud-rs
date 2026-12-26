import { Link, router } from '@inertiajs/react';
import { useEffect, useState } from 'react';

import { AppLayout } from '@/components/layouts';
import { type Leftover, LeftoverList } from '@/components/site-leftovers';
import { panel, SectionHeader, Text } from '@/components/typography';
import { Alert, AlertDescription, AlertTitle } from '@/components/ui/alert';
import { Badge } from '@/components/ui/badge';
import { Button } from '@/components/ui/button';
import { cn } from '@/lib/utils';

type ItemStatus = 'waiting' | 'removing' | 'removed' | 'failed';

type Props = {
    removal: {
        id: number;
        site_name: string;
        backup: string | null;
        backup_in_s3: boolean;
        kept_folder: string | null;
        items: { key: string; label: string; status: ItemStatus; detail: string | null }[];
        leftovers: Leftover[];
        removed_at: string | null;
    };
    is_busy: boolean;
};

const ITEM_COLORS = { waiting: 'zinc', removing: 'blue', removed: 'green', failed: 'red' } as const;
const ITEM_LABELS = { waiting: 'Waiting', removing: 'Removing…', removed: 'Removed', failed: 'Failed' };

/** A removal while it runs, and its report once the Site is gone. */
export default function Removal({ removal, is_busy }: Props) {
    const [submitting, setSubmitting] = useState(false);
    const isRemoved = removal.removed_at !== null;
    const hasStopped = !is_busy && !isRemoved;

    useEffect(() => {
        if (!is_busy) {
            return;
        }
        // Everything, so the Site leaves the sidebar too.
        const timer = window.setInterval(() => router.reload(), 1500);

        return () => window.clearInterval(timer);
    }, [is_busy]);

    return (
        <AppLayout
            title={isRemoved ? `${removal.site_name} is removed` : `Removing ${removal.site_name}`}
            description={
                isRemoved
                    ? 'What was removed from the Shared Server, and what is still there or in AWS.'
                    : 'You can leave this page; removing goes on without it.'
            }
        >
            {hasStopped && (
                <Alert variant="destructive" className="max-w-3xl">
                    <AlertTitle>Removing stopped before it was finished.</AlertTitle>
                    <AlertDescription>
                        <p>The failed line below says why. Trying again goes on from there.</p>
                        <Button
                            size="sm"
                            className="mt-2"
                            disabled={submitting}
                            onClick={() =>
                                router.post(
                                    `/removals/${removal.id}/retry`,
                                    {},
                                    {
                                        onStart: () => setSubmitting(true),
                                        onFinish: () => setSubmitting(false),
                                    },
                                )
                            }
                        >
                            Try again
                        </Button>
                    </AlertDescription>
                </Alert>
            )}

            <section className={cn(panel, 'max-w-3xl space-y-3')}>
                <SectionHeader title="On the Shared Server" />
                <ul className="divide-y divide-zinc-200 text-sm dark:divide-zinc-700">
                    {removal.items.map((item) => (
                        <li key={item.key} className="space-y-1 py-2">
                            <div className="flex items-center gap-3">
                                <span className="font-medium text-zinc-800 dark:text-white">{item.label}</span>
                                <Badge variant={ITEM_COLORS[item.status]} className="ms-auto">
                                    {ITEM_LABELS[item.status]}
                                </Badge>
                            </div>
                            {item.status === 'failed' && item.detail && (
                                <pre className="overflow-auto rounded-lg bg-muted p-3 text-xs whitespace-pre-wrap">
                                    {item.detail}
                                </pre>
                            )}
                        </li>
                    ))}
                </ul>
            </section>

            <section className={cn(panel, 'max-w-3xl space-y-3')}>
                <SectionHeader title="Kept for 30 days" />
                <Text>
                    {removal.backup
                        ? `The final backup of the database, ${removal.backup}, ${removal.backup_in_s3 ? 'in S3' : 'on the Shared Server'}.`
                        : 'No final backup was taken. Only earlier nightly backups are left.'}
                </Text>
                {removal.kept_folder && (
                    <Text>
                        The .env and the storage folder, on the Shared Server in{' '}
                        <span className="font-mono text-xs break-all">{removal.kept_folder}</span>, which only root can
                        read.
                    </Text>
                )}
                {removal.backup && removal.backup_in_s3 && (
                    <Text>
                        A new Site with the same name can restore the backup from its Backups page during those 30 days.
                    </Text>
                )}
            </section>

            <section className={cn(panel, 'max-w-3xl space-y-3')}>
                <SectionHeader title="Not removed" />
                <Text>The Console left these as they are. Remove the ones you no longer need yourself.</Text>
                <LeftoverList leftovers={removal.leftovers} />
            </section>

            {isRemoved && (
                <Button asChild variant="outline" className="self-start">
                    <Link href="/">Back to the Dashboard</Link>
                </Button>
            )}
        </AppLayout>
    );
}
