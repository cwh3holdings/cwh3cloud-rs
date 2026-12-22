import { router, useForm } from '@inertiajs/react';
import { useEffect, useState } from 'react';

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
import { Alert, AlertDescription, AlertTitle } from '@/components/ui/alert';
import { Badge } from '@/components/ui/badge';
import { Button } from '@/components/ui/button';
import { Input } from '@/components/ui/input';
import { Label } from '@/components/ui/label';
import { cn } from '@/lib/utils';

type Status = 'queued' | 'running' | 'succeeded' | 'failed';

type Props = {
    site: {
        name: string;
        kind: 'rust' | 'php';
        storage_bucket: string | null;
        cdn_domain: string | null;
        cdn_distribution_id: string | null;
        cdn_distribution_domain: string | null;
        cdn_status: Status | null;
        cdn_output: string;
    };
    domain: string;
    distribution_status: string | null;
    public_folder: string;
    can_use_cdn: boolean;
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

export default function Cdn({
    site,
    domain,
    distribution_status,
    public_folder,
    can_use_cdn,
    is_configured,
    is_busy,
}: Props) {
    const form = useForm<{ domain: string }>({ domain });
    const [clearing, setClearing] = useState(false);

    useEffect(() => {
        if (!is_busy) {
            return;
        }
        const timer = window.setInterval(
            () => router.reload({ only: ['site', 'is_busy', 'distribution_status'] }),
            3000,
        );

        return () => window.clearInterval(timer);
    }, [is_busy]);

    const setUp = () => {
        form.post(`/sites/${site.name}/cdn`, { preserveScroll: true });
    };

    const clearCache = () => {
        router.post(
            `/sites/${site.name}/cdn/clear-cache`,
            {},
            {
                preserveScroll: true,
                onStart: () => setClearing(true),
                onFinish: () => setClearing(false),
            },
        );
    };

    const status = site.cdn_status;
    const isFinished = status === 'succeeded' || status === 'failed';
    const liveLabel =
        distribution_status === 'Deployed'
            ? 'Live'
            : distribution_status === 'InProgress'
              ? 'Going live'
              : 'Setup done';

    return (
        <AppLayout
            title="CDN"
            description={
                <>
                    <TextLink href={`/sites/${site.name}`}>{site.name}</TextLink>
                    {
                        " · Serves the Site's public files from Amazon CloudFront on a domain of its own, such as cdn.example.com, so they load quickly anywhere in the world."
                    }
                </>
            }
        >
            {!is_configured && (
                <Alert>
                    <AlertTitle>AWS isn't connected here</AlertTitle>
                    <AlertDescription>
                        The Console's .env has no AWS key, so it can't reach CloudFront. The CDN can only be set up on
                        the real Shared Server.
                    </AlertDescription>
                </Alert>
            )}

            {!can_use_cdn ? (
                <div className="space-y-3">
                    <Text>The CDN serves files from the Site's bucket, so set up Storage first.</Text>
                    <Button asChild variant="outline">
                        <a href={`/sites/${site.name}/storage`}>Open Storage</a>
                    </Button>
                </div>
            ) : status === null ? (
                <form
                    className="max-w-2xl space-y-4"
                    onSubmit={(event) => {
                        event.preventDefault();
                    }}
                >
                    <div className="space-y-2">
                        <Label htmlFor="domain">CDN domain</Label>
                        <Input
                            id="domain"
                            value={form.data.domain}
                            onChange={(event) => form.setData('domain', event.target.value)}
                            placeholder="cdn.example.com"
                            autoComplete="off"
                            aria-invalid={form.errors.domain ? true : undefined}
                            required
                        />
                        {form.errors.domain && <p className="text-sm text-destructive">{form.errors.domain}</p>}
                    </div>
                    <Text>Setting up the CDN will:</Text>
                    <ul className="list-disc space-y-1 ps-6 text-sm text-zinc-600 dark:text-zinc-300">
                        <li>
                            Get a free HTTPS certificate for the domain from AWS Certificate Manager. It renews by
                            itself.
                        </li>
                        <li>
                            Create a CloudFront distribution that reads the {public_folder}/ folder of the bucket{' '}
                            <span className="font-mono text-xs">{site.storage_bucket}</span>. The bucket stays private:
                            only this distribution may read it, and only that folder.
                        </li>
                        <li>
                            Point the domain at CloudFront in Route 53. For a domain whose DNS is kept elsewhere, the
                            setup shows the records to add there.
                        </li>
                        <li>Set AWS_URL in the Site's .env, so storage links point at the CDN.</li>
                    </ul>
                    <Text>
                        CloudFront has no monthly fee. The AWS account's first 1 TB and 10 million requests each month
                        are free; after that, for visitors in the US, Canada and Mexico, it's $0.085 per GB and $0.01
                        per 10,000 requests. The certificate, the Route 53 lookups and moving files from S3 to
                        CloudFront are free.
                    </Text>
                    <SetUpButton
                        title={`Set up the CDN for ${site.name}?`}
                        description="CloudFront charges once the account passes 1 TB or 10 million requests a month."
                        label="Set up CDN"
                        disabled={!is_configured || form.processing || form.data.domain.trim() === ''}
                        onConfirm={setUp}
                    />
                </form>
            ) : (
                <>
                    <div className={cn(panel, 'space-y-3')}>
                        <div className="flex flex-wrap items-center gap-3">
                            <SectionHeader title="Domain" />
                            <span className="font-mono text-sm">{site.cdn_domain}</span>
                            {status === 'succeeded' ? (
                                <Badge
                                    className="ms-auto"
                                    variant={distribution_status === 'Deployed' ? 'green' : 'blue'}
                                >
                                    {liveLabel}
                                </Badge>
                            ) : (
                                <Badge className="ms-auto" variant={STATUS_COLORS[status]}>
                                    {`Setup · ${statusLabel(status)}`}
                                </Badge>
                            )}
                        </div>
                        {site.cdn_distribution_domain && (
                            <Text className="text-sm">
                                Served by CloudFront ({site.cdn_distribution_domain}) from the {public_folder}/ folder
                                of {site.storage_bucket}.
                            </Text>
                        )}
                        {distribution_status === 'InProgress' && (
                            <Text className="text-sm">
                                CloudFront is still sending the settings to all its locations, so the domain may not
                                answer everywhere yet.
                            </Text>
                        )}
                        {site.cdn_distribution_id && (
                            <TextLink
                                href={`https://console.aws.amazon.com/cloudfront/v4/home#/distributions/${site.cdn_distribution_id}`}
                                target="_blank"
                                rel="noreferrer"
                                className="block text-sm"
                            >
                                Open in the AWS console
                            </TextLink>
                        )}
                    </div>

                    {site.cdn_distribution_id && is_configured && (
                        <div className="max-w-2xl space-y-3">
                            <SectionHeader title="Cache" />
                            <Text>
                                CloudFront keeps each file for a day. After replacing files under the same names, clear
                                the cache so visitors get the new ones.
                            </Text>
                            <SetUpButton
                                title={`Clear all of ${site.cdn_domain}'s files from CloudFront's cache?`}
                                description="The next request for each file gets it from the bucket again."
                                label="Clear CDN cache"
                                disabled={clearing}
                                onConfirm={clearCache}
                            />
                            <Text className="text-sm">
                                Each clear counts as one path. The AWS account's first 1,000 paths a month are free,
                                then $0.005 each.
                            </Text>
                        </div>
                    )}

                    <div className="space-y-3">
                        <div className="flex flex-wrap items-center gap-3">
                            <SectionHeader title="Setup" />
                            <Badge variant={STATUS_COLORS[status]}>{statusLabel(status)}</Badge>
                            {isFinished && is_configured && (
                                <SetUpButton
                                    size="sm"
                                    title="Run the CDN setup again?"
                                    description="It reuses the certificate and distribution it already made and finishes any step that's left."
                                    label={status === 'failed' ? 'Try again' : 'Run again'}
                                    disabled={form.processing}
                                    onConfirm={setUp}
                                />
                            )}
                        </div>
                        <pre className="max-h-96 overflow-auto rounded-lg bg-muted p-3 text-xs whitespace-pre-wrap">
                            {site.cdn_output || 'Waiting for the queue worker…'}
                        </pre>
                    </div>

                    <div className="max-w-2xl space-y-2">
                        <SectionHeader title="For the Site's app code" />
                        <Text>
                            There's nothing here for you to run. Setup did all of the server's part. This note is for
                            whoever writes the Site's app, usually Claude Code, which learns it from the{' '}
                            <TextLink href="/skills">Claude skills</TextLink>.
                        </Text>
                        <Text>
                            The app puts files the CDN should serve in the {public_folder}/ folder of the bucket, and
                            links to them with the disk's url function. Everything else in the bucket stays private.
                        </Text>
                        <pre className="overflow-auto rounded-lg bg-muted p-3 text-xs">
                            {site.kind === 'php'
                                ? `Storage::put('${public_folder}/ads/banner.png', $contents);\nStorage::disk('s3')->url('${public_folder}/ads/banner.png'); // https://${site.cdn_domain}/${public_folder}/ads/banner.png`
                                : `storage::put("${public_folder}/ads/banner.png", bytes).await?;\nstorage::disk("s3")?.url("${public_folder}/ads/banner.png").await?; // https://${site.cdn_domain}/${public_folder}/ads/banner.png`}
                        </pre>
                        <Text className="text-sm">
                            CloudFront keeps each file for a day unless the file says otherwise, so give a changed file
                            a new name, or clear the cache above after replacing it. Pages on any website may load the
                            files, as ads on other sites need.
                        </Text>
                    </div>
                </>
            )}
        </AppLayout>
    );
}
