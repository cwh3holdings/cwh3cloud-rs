import { router } from '@inertiajs/react';
import { useEffect, useState } from 'react';

import { AppLayout } from '@/components/layouts';
import { SiteSetupNotice } from '@/components/site-setup-notice';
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
import { cn } from '@/lib/utils';

type Status = 'queued' | 'running' | 'succeeded' | 'failed';

type Props = {
    site: {
        name: string;
        kind: 'rust' | 'php';
        setup_status: Status | null;
        storage_bucket: string | null;
        storage_status: Status | null;
        storage_output: string;
    };
    bucket: string;
    domains: string[];
    can_use_storage: boolean;
    is_configured: boolean;
    is_busy: boolean;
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

function SetUpButton({
    title,
    description,
    label,
    disabled,
    onConfirm,
    size,
}: {
    title: string;
    description: string;
    label: string;
    disabled: boolean;
    onConfirm: () => void;
    size?: 'sm';
}) {
    return (
        <AlertDialog>
            <AlertDialogTrigger asChild>
                <Button size={size} disabled={disabled} className={size ? 'ms-auto' : undefined}>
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

export default function Storage({ site, bucket, domains, can_use_storage, is_configured, is_busy }: Props) {
    const isPhp = site.kind === 'php';
    const [submitting, setSubmitting] = useState(false);

    useEffect(() => {
        if (!is_busy) {
            return;
        }
        const timer = window.setInterval(() => router.reload({ only: ['site', 'is_busy'] }), 3000);

        return () => window.clearInterval(timer);
    }, [is_busy]);

    const setUp = () => {
        router.post(
            `/sites/${site.name}/storage`,
            {},
            {
                preserveScroll: true,
                onStart: () => setSubmitting(true),
                onFinish: () => setSubmitting(false),
            },
        );
    };

    const status = site.storage_status;
    const isFinished = status === 'succeeded' || status === 'failed';

    return (
        <AppLayout
            title="Storage"
            description={
                <>
                    <TextLink href={`/sites/${site.name}`}>{site.name}</TextLink>
                    {
                        ' · Gives the Site its own private Amazon S3 bucket for files, such as uploads, that need to survive the Shared Server being rebuilt.'
                    }
                </>
            }
        >
            {!is_configured && (
                <Alert>
                    <AlertTitle>AWS isn't connected here</AlertTitle>
                    <AlertDescription>
                        The Console's .env has no AWS key, so it can't reach Amazon S3. Storage can only be set up on
                        the real Shared Server.
                    </AlertDescription>
                </Alert>
            )}

            {!can_use_storage ? (
                <SiteSetupNotice service="Storage" site={site} />
            ) : status === null ? (
                <div className="max-w-2xl space-y-4">
                    <Text>Setting up storage will:</Text>
                    <ul className="list-disc space-y-1 ps-6 text-sm text-zinc-600 dark:text-zinc-300">
                        <li>
                            Create the private S3 bucket <span className="font-mono text-xs">{bucket}</span>. Nobody can
                            browse it; the Site hands out temporary links to read or upload a file.
                        </li>
                        <li>
                            Let web pages on the Site's Domains use those links, so browsers can upload straight to the
                            bucket. Phone apps don't need this.
                        </li>
                        <li>Clear out uploads that were started but never finished, after a day.</li>
                        <li>Let the Site's own AWS user use this bucket and nothing else in S3.</li>
                        <li>Set FILESYSTEM_DISK=s3, AWS_BUCKET and that user's key in the Site's .env.</li>
                    </ul>
                    <Text>
                        If a bucket or AWS user with these names already exists but CWH3 Cloud didn't create it, such as
                        one left over from an earlier Site, setup stops before changing anything.
                    </Text>
                    <Text>
                        S3 charges for what is stored and downloaded, with no monthly fee: $0.023 per GB stored each
                        month, $0.005 per 1,000 uploads and $0.09 per GB downloaded once the account passes 100 GB a
                        month.
                    </Text>
                    <SetUpButton
                        title={`Set up storage for ${site.name}?`}
                        description="S3 charges $0.023 per GB stored each month. The Site restarts to read its new settings."
                        label="Set up storage"
                        disabled={!is_configured || submitting}
                        onConfirm={setUp}
                    />
                </div>
            ) : (
                <>
                    <div className={cn(panel, 'space-y-3')}>
                        <div className="flex flex-wrap items-center gap-3">
                            <SectionHeader title="Bucket" />
                            <span className="font-mono text-sm">{site.storage_bucket ?? '—'}</span>
                            <Badge className="ms-auto" variant={STATUS_COLORS[status]}>
                                {status === 'succeeded' ? 'Private' : `Setup · ${statusLabel(status)}`}
                            </Badge>
                        </div>
                        <Text className="text-sm">
                            Browsers on {domains.length > 0 ? domains.join(', ') : 'no Domains yet'} may use its
                            temporary links. Unfinished uploads are cleared out after a day.
                        </Text>
                        {site.storage_bucket && (
                            <TextLink
                                href={`https://us-east-1.console.aws.amazon.com/s3/buckets/${site.storage_bucket}`}
                                target="_blank"
                                rel="noreferrer"
                                className="block text-sm"
                            >
                                Open in the AWS console
                            </TextLink>
                        )}
                    </div>

                    <div className="space-y-3">
                        <div className="flex flex-wrap items-center gap-3">
                            <SectionHeader title="Setup" />
                            <Badge variant={STATUS_COLORS[status]}>{statusLabel(status)}</Badge>
                            {isFinished && is_configured && (
                                <SetUpButton
                                    size="sm"
                                    title="Run the storage setup again?"
                                    description="The files stay, but the Site gets a new AWS key and its old one stops working. The Site restarts to read it."
                                    label={status === 'failed' ? 'Try again' : 'Run again'}
                                    disabled={submitting}
                                    onConfirm={setUp}
                                />
                            )}
                        </div>
                        <pre className="max-h-96 overflow-auto rounded-lg bg-muted p-3 text-xs whitespace-pre-wrap">
                            {site.storage_output || 'Waiting for the queue worker…'}
                        </pre>
                    </div>

                    <div className="max-w-2xl space-y-2">
                        <SectionHeader title="For the Site's app code" />
                        <Text>
                            There's nothing here for you to run. Setup did all of the server's part: it made the bucket
                            and put its settings in the Site's .env. This note is for whoever writes the Site's app,
                            usually Claude Code, which learns it from the{' '}
                            <TextLink href="/skills">Claude skills</TextLink>.
                        </Text>
                        <Text>
                            {isPhp
                                ? "The app needs Laravel's S3 package. This line adds it to the app's composer.json, in the Site's repo, not on the server:"
                                : "The app needs Laravel Rust's s3 feature. This line adds it to the app's Cargo.toml, in the Site's repo, not on the server:"}
                        </Text>
                        <pre className="overflow-auto rounded-lg bg-muted p-3 text-xs">
                            {isPhp
                                ? 'composer require league/flysystem-aws-s3-v3 "^3.0" --with-all-dependencies'
                                : 'cargo add laravel-rust --features s3'}
                        </pre>
                        <Text>
                            The app's storage functions then save to the bucket.{' '}
                            {isPhp ? 'Storage::temporaryUrl' : 'storage::temporary_url'} shows a file, and{' '}
                            {isPhp ? 'Storage::temporaryUploadUrl' : 'storage::temporary_upload_url'} lets a browser or
                            phone app upload one straight to the bucket.
                        </Text>
                    </div>
                </>
            )}
        </AppLayout>
    );
}
