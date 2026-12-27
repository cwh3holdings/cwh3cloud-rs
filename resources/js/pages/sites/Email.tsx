import { router } from '@inertiajs/react';
import { useEffect, useState } from 'react';

import { DkimRecordsToAdd, type SendingDomain } from '@/components/dkim-records';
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
        email_status: Status | null;
        email_output: string;
    };
    account: { production: boolean; max_per_day: number } | null;
    domains: SendingDomain[];
    sending_domains: string[];
    domains_to_send_from: string[];
    new_domains: string[];
    from_address: string | null;
    can_use_email: boolean;
    is_configured: boolean;
    is_busy: boolean;
    /** The Console's own email, which sends its alerts. Its key stays out of its .env. */
    is_console: boolean;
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

function DomainBadge({ identity, isConfigured }: { identity: SendingDomain['identity']; isConfigured: boolean }) {
    if (!isConfigured) {
        return <Badge variant="zinc">Can't check without AWS</Badge>;
    }
    if (identity?.verified) {
        return <Badge variant="green">Verified</Badge>;
    }
    if (identity?.dkim_status === 'FAILED') {
        return <Badge variant="red">SES couldn't find the DNS records</Badge>;
    }

    return <Badge variant="amber">Waiting for DNS</Badge>;
}

export default function Email({
    site,
    account,
    domains,
    sending_domains,
    domains_to_send_from,
    new_domains,
    from_address,
    can_use_email,
    is_configured,
    is_busy,
    is_console,
}: Props) {
    const isPhp = site.kind === 'php';
    const [submitting, setSubmitting] = useState(false);
    const status = site.email_status;
    const isFinished = status === 'succeeded' || status === 'failed';
    const isAllVerified = domains.length > 0 && domains.every(({ identity }) => identity?.verified ?? false);

    // Poll quickly while setting up, then slowly until SES has verified every domain.
    const pollEvery = is_busy ? 3000 : status === 'succeeded' && is_configured && !isAllVerified ? 30000 : null;
    useEffect(() => {
        if (pollEvery === null) {
            return;
        }
        const timer = window.setInterval(() => router.reload(), pollEvery);

        return () => window.clearInterval(timer);
    }, [pollEvery]);

    const setUp = () => {
        router.post(
            `/sites/${site.name}/email`,
            {},
            {
                preserveScroll: true,
                onStart: () => setSubmitting(true),
                onFinish: () => setSubmitting(false),
            },
        );
    };

    const several = domains_to_send_from.length > 1;

    return (
        <AppLayout
            title="Email"
            description={
                <>
                    <TextLink href={`/sites/${site.name}`}>{site.name}</TextLink>
                    {is_console
                        ? ' · Lets the Console email you alerts, through Amazon SES from its own domain.'
                        : ' · Lets the Site send email, such as email verification on signup, through Amazon SES from its own domains.'}
                </>
            }
        >
            {!is_configured && (
                <Alert>
                    <AlertTitle>AWS isn't connected here</AlertTitle>
                    <AlertDescription>
                        The Console's .env has no AWS key, so it can't reach Amazon SES. Email can only be set up on the
                        real Shared Server.
                    </AlertDescription>
                </Alert>
            )}

            {account && !account.production && (
                <Alert>
                    <AlertTitle>Amazon SES is still in its sandbox</AlertTitle>
                    <AlertDescription>
                        Until AWS moves the account out of it, email only reaches addresses verified in SES, at most{' '}
                        {account.max_per_day} a day. One request covers every Site.{' '}
                        <TextLink
                            href="https://docs.aws.amazon.com/ses/latest/dg/request-production-access.html"
                            target="_blank"
                            rel="noreferrer"
                        >
                            How to ask AWS
                        </TextLink>
                    </AlertDescription>
                </Alert>
            )}

            {!can_use_email ? (
                site.setup_status === 'succeeded' ? (
                    <Text>Email can be set up once the Site has a Domain to send from.</Text>
                ) : (
                    <SiteSetupNotice service="Email" site={site} />
                )
            ) : status === null ? (
                <div className="max-w-2xl space-y-4">
                    <Text>Setting up email will:</Text>
                    <ul className="list-disc space-y-1 ps-6 text-sm text-zinc-600 dark:text-zinc-300">
                        <li>
                            {several
                                ? `Add ${domains_to_send_from.join(', ')} to Amazon SES and put each one's 3 DKIM records in Route 53, so SES can check the Site owns them. For a domain whose DNS is kept elsewhere, this page shows you the records to add.`
                                : `Add ${domains_to_send_from.join(', ')} to Amazon SES and put its 3 DKIM records in Route 53, so SES can check the Site owns it. If its DNS is kept elsewhere, this page shows you the records to add.`}
                        </li>
                        <li>
                            {several
                                ? 'Give the Site its own AWS user that can only send email from those domains.'
                                : 'Give the Site its own AWS user that can only send email from that domain.'}
                        </li>
                        <li>
                            {is_console
                                ? "Keep that user's key, encrypted, in the Console's database."
                                : "Set MAIL_MAILER=ses, MAIL_FROM_ADDRESS, MAIL_FROM_DOMAINS and that user's key in the Site's .env."}
                        </li>
                    </ul>
                    <Text>
                        If an AWS user with the Site's name already exists but CWH3 Cloud didn't create it, setup stops
                        before changing it. A DKIM record name that already has another record in Route 53 stops it too.
                    </Text>
                    <Text>
                        SES charges for each email sent, with no monthly fee: $0.10 per 1,000 emails without a plan, or
                        $0.16 per 1,000 on its Essentials plan.
                    </Text>
                    <SetUpButton
                        title={`Set up email for ${site.name}?`}
                        description={
                            is_console
                                ? 'SES charges for each email it sends.'
                                : 'SES charges for each email it sends. The Site restarts to read its new settings.'
                        }
                        label="Set up email"
                        disabled={!is_configured || submitting}
                        onConfirm={setUp}
                    />
                </div>
            ) : (
                <>
                    <div className={cn(panel, 'space-y-4')}>
                        <div className="flex flex-wrap items-center gap-3">
                            <SectionHeader title="Sends from" />
                            <span className="font-mono text-sm">{from_address ?? '—'}</span>
                            {status !== 'succeeded' && (
                                <Badge className="ms-auto" variant={STATUS_COLORS[status]}>
                                    Setup · {statusLabel(status)}
                                </Badge>
                            )}
                        </div>
                        <Text className="text-sm">
                            {is_console
                                ? 'Alerts come from this address.'
                                : sending_domains.length > 1
                                  ? "This is the default. The Site's code can send from any address at these domains, which its .env lists in MAIL_FROM_DOMAINS."
                                  : "The Site's code can send from any address at this domain; this one is the default."}
                        </Text>
                        {domains.map((sending) => {
                            const { domain, identity } = sending;
                            const isToAdd = identity !== null && !identity.verified && !sending.is_in_route53;
                            return (
                                <div key={domain} className="space-y-2 border-t pt-3">
                                    <div className="flex flex-wrap items-center gap-3">
                                        <span className="font-mono text-sm">{domain}</span>
                                        {status === 'succeeded' && (
                                            <span className="ms-auto">
                                                <DomainBadge identity={identity} isConfigured={is_configured} />
                                            </span>
                                        )}
                                    </div>
                                    <DkimRecordsToAdd sending={sending} />
                                    {identity && !isToAdd && identity.records.length > 0 && (
                                        <div className="space-y-1">
                                            <Text className="text-sm font-medium">DKIM records (CNAME)</Text>
                                            <ul className="space-y-1 font-mono text-xs">
                                                {identity.records.map((record) => (
                                                    <li key={record.name} className="break-all">
                                                        {record.name} → {record.value}
                                                    </li>
                                                ))}
                                            </ul>
                                        </div>
                                    )}
                                </div>
                            );
                        })}
                    </div>

                    {new_domains.length > 0 && (
                        <Alert>
                            <AlertTitle>The Site has a new domain to send from</AlertTitle>
                            <AlertDescription>
                                Run the setup again to add {new_domains.join(', ')} to Amazon SES and let the Site send
                                from it.
                            </AlertDescription>
                        </Alert>
                    )}

                    <div className="space-y-3">
                        <div className="flex flex-wrap items-center gap-3">
                            <SectionHeader title="Setup" />
                            <Badge variant={STATUS_COLORS[status]}>{statusLabel(status)}</Badge>
                            {isFinished && is_configured && (
                                <SetUpButton
                                    size="sm"
                                    title="Run the email setup again?"
                                    description={
                                        is_console
                                            ? 'The Console gets a new AWS key and its old one stops working.'
                                            : 'The Site gets a new AWS key and its old one stops working. The Site restarts to read it.'
                                    }
                                    label={status === 'failed' ? 'Try again' : 'Run again'}
                                    disabled={submitting}
                                    onConfirm={setUp}
                                />
                            )}
                        </div>
                        <pre className="max-h-96 overflow-auto rounded-lg bg-muted p-3 text-xs whitespace-pre-wrap">
                            {site.email_output || 'Waiting for the queue worker…'}
                        </pre>
                    </div>

                    {is_console ? (
                        <Text>
                            Choose where alerts go, and send a test, on the{' '}
                            <TextLink href="/alerts/settings">Alert settings page</TextLink>.
                        </Text>
                    ) : (
                        <div className="max-w-2xl space-y-2">
                            <SectionHeader title="For the Site's app code" />
                            <Text>
                                There's nothing here for you to run. Setup did all of the server's part, including the
                                Site's .env. This note is for whoever writes the Site's app, usually Claude Code, which
                                learns it from the <TextLink href="/skills">Claude skills</TextLink>.
                            </Text>
                            <Text>
                                {isPhp
                                    ? "The app needs the AWS package so its mailer can send through SES. This line adds it to the app's composer.json, in the Site's repo, not on the server:"
                                    : "The app needs Laravel Rust's ses feature so its mailer can send through SES. This line adds it to the app's Cargo.toml, in the Site's repo, not on the server:"}
                            </Text>
                            <pre className="overflow-auto rounded-lg bg-muted p-3 text-xs">
                                {isPhp ? 'composer require aws/aws-sdk-php' : 'cargo add laravel-rust --features ses'}
                            </pre>
                            <Text>
                                {isPhp
                                    ? 'To require email verification on signup, the User model implements MustVerifyEmail and the routes use the verified middleware.'
                                    : 'To require email verification on signup, the User model derives MustVerifyEmail and the routes use the RequireVerifiedEmail middleware.'}
                            </Text>
                        </div>
                    )}
                </>
            )}
        </AppLayout>
    );
}
