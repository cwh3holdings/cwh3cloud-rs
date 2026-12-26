import { router, useForm } from '@inertiajs/react';
import { type FormEvent, type ReactNode, useEffect, useState } from 'react';

import { CopyBlock } from '@/components/copy-block';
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
import { Checkbox } from '@/components/ui/checkbox';
import { formatBytes } from '@/lib/bytes';
import { timeAgo } from '@/lib/time';
import { cn } from '@/lib/utils';

type Action = 'take_offline' | 'put_online' | 'backup' | 'skip_backup' | 'remove';

type AwsItem = 'dns' | 'cdn' | 'user';

/** One thing the Console looked up in AWS (site_removal::AwsCheck). */
type AwsCheck = {
    key: AwsItem | 'cdn_record';
    name: string;
    state: 'removable' | 'stays' | 'gone' | 'unknown';
    reason: string | null;
    url: string | null;
};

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
    /** Whether the Console may remove things in AWS. Null without an AWS key, and while a step runs. */
    aws: { state: 'ready' } | { state: 'missing'; paste: string } | { state: 'unknown'; reason: string } | null;
    /** What can be removed there. Null whenever `aws` is. */
    aws_checks: AwsCheck[] | null;
    /** The leftovers that may be removed along with the Site. */
    aws_items: AwsItem[];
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

const AWS_NOTES: Record<AwsItem, string> = {
    dns: 'Their records in Route 53, which point at this server.',
    cdn: 'Its DNS records, CloudFront distribution and certificate. CloudFront takes a few minutes. The files stay in the bucket.',
    user: 'The user the Site reached its bucket and Amazon SES with, and its key.',
};

const CLOUDSHELL_URL = 'https://console.aws.amazon.com/cloudshell/home?region=us-east-1';

/** Looks everything up in AWS again. */
function CheckAgain() {
    const [checking, setChecking] = useState(false);

    return (
        <Button
            size="sm"
            variant="outline"
            disabled={checking}
            onClick={() =>
                router.reload({
                    only: ['aws', 'aws_checks'],
                    onStart: () => setChecking(true),
                    onFinish: () => setChecking(false),
                })
            }
        >
            {checking ? 'Checking…' : 'Check again'}
        </Button>
    );
}

/** The one-time paste that lets the Console remove things in AWS. */
function AwsPermission({ aws }: { aws: Exclude<Props['aws'], { state: 'ready' } | null> }) {
    return (
        <Alert>
            <AlertTitle>
                {aws.state === 'missing'
                    ? "The Console may not remove these yet, so they'll stay."
                    : "AWS couldn't say whether the Console may remove these, so they'll stay."}
            </AlertTitle>
            <AlertDescription className="space-y-3">
                {aws.state === 'missing' ? (
                    <>
                        <p>
                            To allow it, open{' '}
                            <TextLink href={CLOUDSHELL_URL} target="_blank" rel="noreferrer">
                                AWS CloudShell
                            </TextLink>
                            , paste this and press Enter. You do this once for this server, not for each Site.
                        </p>
                        <div className="max-h-48 w-full overflow-y-auto">
                            <CopyBlock text={aws.paste} />
                        </div>
                    </>
                ) : (
                    <p>{aws.reason}</p>
                )}
                <CheckAgain />
            </AlertDescription>
        </Alert>
    );
}

export default function Remove({
    site,
    removal,
    server,
    aws,
    aws_checks,
    aws_items,
    items,
    leftovers,
    is_backed_up,
    is_busy,
}: Props) {
    const [submitting, setSubmitting] = useState(false);
    const form = useForm({ name: '', password: '', dns: true, cdn: true, user: true });
    // While a step runs AWS isn't asked, so what it said last stays on the page.
    const [checks, setChecks] = useState(aws_checks);
    if (aws_checks !== null && aws_checks !== checks) {
        setChecks(aws_checks);
    }
    const isOffline = site.offline_at !== null;
    const waits = is_busy || submitting;

    useEffect(() => {
        if (!is_busy) {
            return;
        }
        const timer = window.setInterval(
            () => router.reload({ only: ['site', 'removal', 'aws', 'aws_checks', 'is_busy', 'is_backed_up'] }),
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
        form.transform((data) => ({
            ...data,
            dns: chosen.some((leftover) => leftover.key === 'dns'),
            cdn: chosen.some((leftover) => leftover.key === 'cdn'),
            user: chosen.some((leftover) => leftover.key === 'user'),
        }));
        form.post(`/sites/${site.name}/remove`, {
            preserveScroll: true,
            onError: () => form.setData('password', ''),
        });
    };

    const mayRemove = aws?.state === 'ready';
    const checksOf = (...keys: string[]) => (checks ?? []).filter((check) => keys.includes(check.key));
    const unknownOf = (key: string) =>
        checksOf(key, ...(key === 'cdn' ? ['cdn_record'] : [])).filter((check) => check.state === 'unknown');
    // Offered unless AWS said that none of it can go. Without an AWS key there is nothing to choose.
    const optional = leftovers
        .filter((leftover) => aws_items.some((key) => key === leftover.key) && (aws !== null || is_busy))
        .filter((leftover) => {
            const found = checksOf(leftover.key);

            return (
                found.length === 0 || found.some((check) => check.state === 'removable' || check.state === 'unknown')
            );
        })
        .map((leftover) =>
            leftover.key === 'dns' && checks !== null
                ? {
                      ...leftover,
                      names: checksOf('dns')
                          .filter((check) => check.state === 'removable' || check.state === 'unknown')
                          .map((check) => check.name),
                  }
                : leftover,
        );
    const isOptional = (key: string) => optional.some((leftover) => leftover.key === key);
    const canRemove = (key: string) =>
        mayRemove && checksOf(key).some((check) => check.state === 'removable') && unknownOf(key).length === 0;
    const chosen = optional.filter((leftover) => canRemove(leftover.key) && form.data[leftover.key as AwsItem]);
    const cdnRecord = checksOf('cdn_record')[0];
    const staying = [
        ...checksOf('dns')
            .filter((check) => check.state === 'stays')
            .map((check) => ({ ...check, label: 'DNS record', names: [check.name], note: check.reason })),
        ...(isOptional('cdn') && cdnRecord?.state === 'stays'
            ? [{ ...cdnRecord, label: "The CDN's DNS record", names: [cdnRecord.name], note: cdnRecord.reason }]
            : []),
        ...leftovers
            .filter((leftover) => !isOptional(leftover.key))
            .filter((leftover) => leftover.key !== 'dns' || checksOf('dns').length === 0)
            .filter((leftover) => !checksOf(leftover.key).some((check) => check.state === 'gone'))
            .map((leftover) => ({ ...leftover, note: checksOf(leftover.key)[0]?.reason })),
    ];
    const gone = checksOf('dns', 'cdn', 'user').filter((check) => check.state === 'gone');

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
                    {' · Takes the Site offline, backs it up, and removes it.'}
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
                {optional.length > 0 && (
                    <>
                        <Text>Removed in AWS as well, if ticked:</Text>
                        <ul className="space-y-3 text-sm">
                            {optional.map((leftover) => {
                                const key = leftover.key as AwsItem;
                                const unknown = unknownOf(key);

                                return (
                                    <li key={key}>
                                        <label className="flex flex-wrap items-start gap-x-3 gap-y-1 sm:flex-nowrap">
                                            <Checkbox
                                                className="mt-0.5"
                                                checked={canRemove(key) && form.data[key]}
                                                disabled={!canRemove(key) || waits}
                                                onCheckedChange={(checked) => form.setData(key, checked === true)}
                                            />
                                            <span className="min-w-0 grow basis-4/5 sm:basis-0">
                                                <span className="font-medium text-zinc-800 dark:text-white">
                                                    {leftover.label}
                                                </span>{' '}
                                                <span className="font-mono text-xs break-all text-zinc-500 dark:text-zinc-400">
                                                    {leftover.names.join(', ')}
                                                </span>
                                                {(key !== 'dns' || unknown.length === 0) && (
                                                    <span className="block text-zinc-500 dark:text-zinc-400">
                                                        {key === 'cdn' && cdnRecord?.state === 'stays'
                                                            ? 'Its CloudFront distribution and certificate. CloudFront takes a few minutes. The files stay in the bucket.'
                                                            : AWS_NOTES[key]}
                                                    </span>
                                                )}
                                                {unknown.map((check) => (
                                                    <span
                                                        key={check.name}
                                                        className="block text-zinc-500 dark:text-zinc-400"
                                                    >
                                                        {check.name}: {check.reason}
                                                    </span>
                                                ))}
                                            </span>
                                            {mayRemove && (
                                                <Badge
                                                    variant={unknown.length > 0 ? 'amber' : 'green'}
                                                    className="max-sm:ms-7"
                                                >
                                                    {unknown.length > 0 ? "Couldn't check" : 'Can be removed'}
                                                </Badge>
                                            )}
                                        </label>
                                    </li>
                                );
                            })}
                        </ul>
                        {aws !== null && aws.state !== 'ready' && <AwsPermission aws={aws} />}
                        {mayRemove && optional.some((leftover) => unknownOf(leftover.key).length > 0) && (
                            <div className="space-y-2">
                                <Text>What couldn't be checked can't be ticked, and stays.</Text>
                                <CheckAgain />
                            </div>
                        )}
                    </>
                )}
                {gone.length > 0 && (
                    <>
                        <Text>Nothing to remove for these:</Text>
                        <ul className="list-disc space-y-1 ps-6 text-sm text-zinc-600 dark:text-zinc-300">
                            {gone.map((check) => (
                                <li key={check.name}>
                                    <span className="font-mono text-xs break-all">{check.name}</span>: {check.reason}
                                </li>
                            ))}
                        </ul>
                    </>
                )}
                <Text>Not removed. These stay as they are, and you can remove them yourself:</Text>
                <LeftoverList leftovers={staying} />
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
                <Text>
                    Removes the Site from the Shared Server
                    {chosen.length > 0 &&
                        `, and from AWS its ${new Intl.ListFormat('en').format(chosen.map((leftover) => leftover.label))}`}
                    . This can't be undone.
                </Text>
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
