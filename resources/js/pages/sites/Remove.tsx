import { router, useForm } from '@inertiajs/react';
import { type FormEvent, type ReactNode, useEffect, useState } from 'react';

import { FormField } from '@/components/form-field';
import { AppLayout } from '@/components/layouts';
import { type Leftover, LeftoverList } from '@/components/site-leftovers';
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
import { Alert, AlertDescription, AlertTitle } from '@/components/ui/alert';
import { Badge } from '@/components/ui/badge';
import { Button } from '@/components/ui/button';
import { formatBytes } from '@/lib/bytes';
import { timeAgo } from '@/lib/time';
import { cn } from '@/lib/utils';

type Action = 'take_offline' | 'put_online' | 'backup' | 'skip_backup' | 'remove';

type Props = {
    site: { name: string; offline_at: string | null };
    /** Null until the Site is taken offline for the first time. */
    removal: {
        action: Action;
        status: 'queued' | 'running' | 'succeeded' | 'failed';
        output: string;
        backup: string | null;
        backup_in_s3: boolean;
    } | null;
    /** Null when the Shared Server couldn't say. */
    server: {
        database_bytes: number | null;
        storage_bytes: number | null;
        backups_in_s3: boolean;
        queue: boolean;
        scheduler: boolean;
        realtime: boolean;
    } | null;
    items: string[];
    leftovers: Leftover[];
    is_backed_up: boolean;
    is_busy: boolean;
};

const DOING: Record<Action, string> = {
    take_offline: 'Taking the Site offline…',
    put_online: 'Putting the Site back online…',
    backup: 'Taking the final backup…',
    skip_backup: 'Going on without a backup…',
    remove: 'Removing the Site…',
};

const FAILED: Record<Action, string> = {
    take_offline: "The Site couldn't be taken offline.",
    put_online: "The Site couldn't be put back online.",
    backup: "The final backup didn't work.",
    skip_backup: "That didn't work.",
    remove: "The Site couldn't be removed.",
};

function Step({
    number,
    title,
    done,
    children,
}: {
    number: number;
    title: string;
    done?: string;
    children: ReactNode;
}) {
    return (
        <section className={cn(panel, 'max-w-3xl space-y-3')}>
            <div className="flex flex-wrap items-center gap-3">
                <SectionHeader title={`${number}. ${title}`} />
                {done && (
                    <Badge variant="green" className="ms-auto">
                        {done}
                    </Badge>
                )}
            </div>
            {children}
        </section>
    );
}

function ConfirmButton({
    title,
    description,
    label,
    variant = 'default',
    disabled,
    onConfirm,
}: {
    title: string;
    description: string;
    label: string;
    variant?: 'default' | 'outline';
    disabled: boolean;
    onConfirm: () => void;
}) {
    return (
        <AlertDialog>
            <AlertDialogTrigger asChild>
                <Button variant={variant} disabled={disabled}>
                    {label}
                </Button>
            </AlertDialogTrigger>
            <AlertDialogContent>
                <AlertDialogHeader>
                    <AlertDialogTitle>{title}</AlertDialogTitle>
                    <AlertDialogDescription>{description}</AlertDialogDescription>
                </AlertDialogHeader>
                <AlertDialogFooter>
                    <AlertDialogCancel>Cancel</AlertDialogCancel>
                    <AlertDialogAction onClick={onConfirm}>{label}</AlertDialogAction>
                </AlertDialogFooter>
            </AlertDialogContent>
        </AlertDialog>
    );
}

export default function Remove({ site, removal, server, items, leftovers, is_backed_up, is_busy }: Props) {
    const [submitting, setSubmitting] = useState(false);
    const form = useForm({ name: '', password: '' });
    const isOffline = site.offline_at !== null;
    const waits = is_busy || submitting;

    useEffect(() => {
        if (!is_busy) {
            return;
        }
        const timer = window.setInterval(
            () => router.reload({ only: ['site', 'removal', 'is_busy', 'is_backed_up'] }),
            2000,
        );

        return () => window.clearInterval(timer);
    }, [is_busy]);

    const run = (step: string) =>
        router.post(
            `/sites/${site.name}/remove/${step}`,
            {},
            {
                preserveScroll: true,
                onStart: () => setSubmitting(true),
                onFinish: () => setSubmitting(false),
            },
        );

    const remove = (event: FormEvent) => {
        event.preventDefault();
        form.post(`/sites/${site.name}/remove`, {
            preserveScroll: true,
            onError: () => form.setData('password', ''),
        });
    };

    const services = [
        server?.queue && 'queue worker',
        server?.scheduler && 'scheduler',
        server?.realtime && 'Realtime',
    ].filter((service) => typeof service === 'string');

    return (
        <AppLayout
            title="Remove Site"
            description={
                <>
                    <TextLink href={`/sites/${site.name}`}>{site.name}</TextLink>
                    {' · Takes the Site offline, backs it up, and removes it from the Shared Server.'}
                </>
            }
        >
            {removal?.status === 'failed' && (
                <Alert variant="destructive" className="max-w-3xl">
                    <AlertTitle>{FAILED[removal.action]}</AlertTitle>
                    <AlertDescription>The log at the bottom says why.</AlertDescription>
                </Alert>
            )}

            <Step number={1} title="Check what goes and what stays">
                <Text>Removed from the Shared Server:</Text>
                <ul className="list-disc space-y-1 ps-6 text-sm text-zinc-600 dark:text-zinc-300">
                    {items.map((item) => (
                        <li key={item}>
                            {item}
                            {item === 'Database' &&
                                server?.database_bytes != null &&
                                ` (${formatBytes(server.database_bytes)})`}
                        </li>
                    ))}
                </ul>
                <Text>
                    Its .env and the files in its storage folder
                    {server?.storage_bytes != null && ` (${formatBytes(server.storage_bytes)})`} are kept on the server
                    for 30 days, where only root can read them, and are then deleted.
                </Text>
                <Text>Not removed. These stay as they are, and you can remove them yourself:</Text>
                <LeftoverList leftovers={leftovers} />
            </Step>

            <Step number={2} title="Take it offline" done={isOffline && !waits ? 'Offline' : undefined}>
                {isOffline ? (
                    <Text>
                        Taken offline {timeAgo(site.offline_at ?? '')}. Visitors see “This site is offline.”, pushes
                        don't deploy it, and its alerts are paused. It can stay like this for as long as you like.
                    </Text>
                ) : (
                    <Text>
                        Stops the app
                        {services.length > 0 && ` (with its ${new Intl.ListFormat('en').format(services)})`} and shows
                        visitors “This site is offline.” Nothing is deleted, and you can put it back online.
                    </Text>
                )}
                {isOffline ? (
                    <Button variant="outline" disabled={waits} onClick={() => run('online')}>
                        Put back online
                    </Button>
                ) : (
                    <ConfirmButton
                        title={`Take ${site.name} offline?`}
                        description="Visitors can't use it until you put it back online. A job that is running gets to finish."
                        label="Take offline"
                        disabled={waits}
                        onConfirm={() => run('offline')}
                    />
                )}
            </Step>

            <Step
                number={3}
                title="Take a final backup"
                done={is_backed_up && !waits ? (removal?.backup ? 'Backed up' : 'Skipped') : undefined}
            >
                <Text>
                    {removal?.backup && is_backed_up
                        ? `Backup ${removal.backup} is ${removal.backup_in_s3 ? 'in S3, which keeps it for 30 days.' : 'on the Shared Server, and is kept for 30 days after the Site is removed.'}`
                        : `Copies the database one last time${server?.backups_in_s3 ? ' to S3, which keeps it for 30 days' : ''}. If it fails, nothing is removed.`}
                </Text>
                <div className="flex flex-wrap gap-3">
                    <Button
                        variant={is_backed_up ? 'outline' : 'default'}
                        disabled={!isOffline || waits}
                        onClick={() => run('backup')}
                    >
                        {is_backed_up && removal?.backup ? 'Back up again' : 'Take final backup'}
                    </Button>
                    {!is_backed_up && (
                        <ConfirmButton
                            title="Go on without a final backup?"
                            description="Once the Site is removed, only its earlier nightly backups are left, and they are deleted after 30 days."
                            label="Skip the backup"
                            variant="outline"
                            disabled={!isOffline || waits}
                            onConfirm={() => run('skip-backup')}
                        />
                    )}
                </div>
            </Step>

            <Step number={4} title="Remove it">
                <Text>This can't be undone.</Text>
                <form onSubmit={remove} className="max-w-sm space-y-4">
                    <FormField
                        label={`Type ${site.name} to confirm`}
                        name="name"
                        autoComplete="off"
                        value={form.data.name}
                        error={form.errors.name}
                        disabled={!is_backed_up || waits}
                        onChange={(event) => form.setData('name', event.target.value)}
                    />
                    <FormField
                        label="Your password"
                        name="password"
                        type="password"
                        autoComplete="current-password"
                        value={form.data.password}
                        error={form.errors.password}
                        disabled={!is_backed_up || waits}
                        onChange={(event) => form.setData('password', event.target.value)}
                    />
                    <Button
                        type="submit"
                        variant="destructive"
                        disabled={
                            !is_backed_up ||
                            waits ||
                            form.processing ||
                            form.data.name !== site.name ||
                            form.data.password === ''
                        }
                    >
                        Remove {site.name}
                    </Button>
                </form>
            </Step>

            {removal && (is_busy || removal.output !== '') && (
                <div className="max-w-3xl space-y-3">
                    <div className="flex items-center gap-3">
                        <SectionHeader title="Log" />
                        {is_busy && <Badge variant="blue">{DOING[removal.action]}</Badge>}
                    </div>
                    <pre className="max-h-96 overflow-auto rounded-lg bg-muted p-3 text-xs whitespace-pre-wrap">
                        {removal.output || 'Waiting for the queue worker…'}
                    </pre>
                </div>
            )}
        </AppLayout>
    );
}
