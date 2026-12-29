import { Form, router } from '@inertiajs/react';
import { XCircle } from 'lucide-react';
import { useEffect, useState } from 'react';

import { Callout } from '@/components/callout';
import { DkimRecordsToAdd, type SendingDomain } from '@/components/dkim-records';
import { FormField } from '@/components/form-field';
import { AppLayout } from '@/components/layouts';
import { Heading, Text, TextLink } from '@/components/typography';
import { Badge } from '@/components/ui/badge';
import { Button } from '@/components/ui/button';
import { timeAgo } from '@/lib/time';

interface Props {
    is_on: boolean;
    email: string;
    outside_check_url: string | null;
    tested_at: string | null;
    /** Alerts come from `alerts@` this domain. */
    from_domain: string | null;
    /** Domains Amazon SES has verified for the Sites' email, so alerts can come from them right away. */
    verified_domains: string[];
    /** Whether alerts can really be sent, and if not, what is missing (src/support/alerts/mod.rs). */
    sender:
        | { state: 'no_aws_key' | 'not_set_up' | 'setting_up' | 'setup_failed' | 'ready' }
        | ({ state: 'unverified' } & SendingDomain)
        | { state: 'unknown'; reason: string };
    send_error: string | null;
    checked_at: number | null;
    limits: { cpu_baseline: number; memory_percent: number; disk_percent: number; email_percent: number };
}

function Rules({ limits }: { limits: Props['limits'] }) {
    const rules = [
        ['CPU', `averages above ${limits.cpu_baseline}% for 2 hours, or stays above 90% for 15 minutes`],
        ['Memory', `stays above ${limits.memory_percent}% for 10 minutes`],
        ['Disk', `is ${limits.disk_percent}% full`],
        ['Email', `reaches ${limits.email_percent}% of Amazon SES's daily limit, or AWS reviews or pauses it`],
        ['Queues', 'have a job waiting for 15 minutes, a job that failed, or a worker that keeps crashing'],
        ['Sites', "don't answer for 3 minutes"],
        ['Server', 'loses Postgres, Caddy or the queue worker for 3 minutes, or the nightly backup fails'],
    ];

    return (
        <div className="space-y-2">
            <Heading>What sends an alert</Heading>
            <ul className="space-y-1 text-sm text-zinc-600 dark:text-zinc-300">
                {rules.map(([what, when]) => (
                    <li key={what}>
                        <span className="font-medium text-zinc-800 dark:text-white">{what}</span> {when}
                    </li>
                ))}
            </ul>
            <Text>
                You get one email when a problem starts, one a day while it lasts, and one when it&apos;s over. Every
                alert shows on the Alerts page too.
            </Text>
        </div>
    );
}

export default function AlertSettings({
    is_on,
    email,
    outside_check_url,
    tested_at,
    from_domain,
    verified_domains,
    sender,
    send_error,
    checked_at,
    limits,
}: Props) {
    const [busy, setBusy] = useState(false);
    const isReady = sender.state === 'ready';
    const [domain, setDomain] = useState(from_domain ?? '');
    const refreshMs = sender.state === 'unverified' ? 30_000 : sender.state === 'setting_up' ? 3_000 : null;

    // Notices by itself when the sender has been set up and Amazon SES has verified its domain.
    useEffect(() => {
        if (refreshMs === null) {
            return;
        }
        const timer = window.setInterval(() => router.reload({ only: ['sender'] }), refreshMs);

        return () => window.clearInterval(timer);
    }, [refreshMs]);

    const visit = { preserveScroll: true, onStart: () => setBusy(true), onFinish: () => setBusy(false) };

    return (
        <AppLayout
            title="Alert settings"
            description={
                <>
                    <TextLink href="/alerts">Alerts</TextLink>
                    {' · Get an email when the Shared Server or a Site has a problem'}
                </>
            }
        >
            <div className="w-full max-w-lg space-y-8">
                {is_on && !isReady && sender.state !== 'setting_up' && (
                    <Callout variant="destructive" icon={<XCircle />} heading="Alerts can't reach you now">
                        {verified_domains.length > 0
                            ? 'Choose a domain below that can already send, and save.'
                            : 'They start again once the Console can send email.'}
                    </Callout>
                )}
                {sender.state === 'no_aws_key' && (
                    <Callout variant="warning" heading="AWS isn't connected here">
                        The Console&apos;s .env has no AWS key, so it can&apos;t send email.
                    </Callout>
                )}
                {sender.state === 'setting_up' && (
                    <Callout heading="Setting up the sender">
                        The Console is setting up its email with Amazon SES, which takes about a minute.
                    </Callout>
                )}
                {sender.state === 'setup_failed' && (
                    <Callout variant="destructive" icon={<XCircle />} heading="Setting up the sender failed">
                        <TextLink href="/sites/console/email">See why on the Console&apos;s Email page</TextLink>, or
                        save again to retry.
                    </Callout>
                )}
                {sender.state === 'unknown' && (
                    <Callout variant="warning" heading="Amazon SES couldn't say whether email can be sent">
                        {sender.reason} Reload this page to ask again.
                    </Callout>
                )}
                {isReady && send_error && (
                    <Callout variant="destructive" icon={<XCircle />} heading="The last alert couldn't be emailed">
                        {send_error} The Console tries again every 5 minutes.
                    </Callout>
                )}

                <Form action="/alerts/settings" method="put" className="w-full space-y-6">
                    {({ errors, processing }) => (
                        <>
                            <FormField
                                label="Email"
                                name="email"
                                type="email"
                                defaultValue={email}
                                required
                                autoComplete="email"
                                description="Alerts go to this address."
                                error={errors.email}
                            />
                            <div className="space-y-2">
                                <FormField
                                    label="Send from"
                                    name="from_domain"
                                    value={domain}
                                    onChange={(event) => setDomain(event.target.value)}
                                    placeholder="example.com"
                                    required
                                    autoComplete="off"
                                    autoCapitalize="none"
                                    spellCheck={false}
                                    description={`The domain alerts come from, as alerts@${domain || 'example.com'}. One in this AWS account's Route 53 needs no DNS work from you.`}
                                    error={errors.from_domain}
                                />
                                {verified_domains.length > 0 && (
                                    <div className="flex flex-wrap items-center gap-2">
                                        <Text>Can send right away:</Text>
                                        {verified_domains.map((verified) => (
                                            <Button
                                                key={verified}
                                                type="button"
                                                size="sm"
                                                variant="outline"
                                                aria-pressed={domain === verified}
                                                onClick={() => setDomain(verified)}
                                            >
                                                {verified}
                                            </Button>
                                        ))}
                                    </div>
                                )}
                            </div>
                            <FormField
                                label="Outside check (optional)"
                                name="outside_check_url"
                                type="url"
                                defaultValue={outside_check_url ?? ''}
                                placeholder="https://hc-ping.com/…"
                                autoComplete="off"
                                description="The server can't tell you that it is down itself. A service such as Healthchecks.io can: create a check there with a period of 1 minute and a grace time of 5 minutes, and paste its ping URL here."
                                error={errors.outside_check_url}
                            />
                            <Button
                                type="submit"
                                disabled={processing || sender.state === 'no_aws_key' || sender.state === 'setting_up'}
                            >
                                {is_on ? 'Save' : 'Turn on alerts'}
                            </Button>
                        </>
                    )}
                </Form>

                {sender.state === 'unverified' && (
                    <div className="space-y-3 rounded-xl border p-4">
                        <div className="flex flex-wrap items-center justify-between gap-2">
                            <Heading>Waiting for {sender.domain}</Heading>
                            <Badge variant="amber">Not verified yet</Badge>
                        </div>
                        <Text>
                            Amazon SES has to verify {sender.domain} before alerts can come from it. This page checks
                            every 30 seconds.{verified_domains.length > 0 && ' Or choose a verified domain above.'}
                        </Text>
                        {verified_domains.length > 0 ? (
                            <details className="space-y-3">
                                <summary className="cursor-pointer text-sm font-medium">
                                    Verify {sender.domain} instead
                                </summary>
                                <DkimRecordsToAdd sending={sender} />
                            </details>
                        ) : (
                            <DkimRecordsToAdd sending={sender} />
                        )}
                    </div>
                )}

                {is_on && (
                    <div className="space-y-3 rounded-xl border p-4">
                        <div className="flex flex-wrap items-center justify-between gap-2">
                            <Heading>Sending</Heading>
                            {isReady && <Badge variant="green">Domain verified</Badge>}
                        </div>
                        <Text>
                            {tested_at
                                ? `Amazon SES last accepted a test ${timeAgo(tested_at)}.`
                                : 'No test has been sent to this address yet.'}
                            {checked_at !== null &&
                                ` The checks last ran ${timeAgo(new Date(checked_at * 1000).toISOString())}.`}
                        </Text>
                        <div className="flex flex-wrap gap-2">
                            <Button
                                size="sm"
                                disabled={busy || !isReady}
                                onClick={() => router.post('/alerts/settings/test', {}, visit)}
                            >
                                Send a test
                            </Button>
                            <Button
                                size="sm"
                                variant="outline"
                                disabled={busy}
                                onClick={() => router.delete('/alerts/settings', visit)}
                            >
                                Turn off emails
                            </Button>
                        </div>
                    </div>
                )}

                <Rules limits={limits} />
            </div>
        </AppLayout>
    );
}
