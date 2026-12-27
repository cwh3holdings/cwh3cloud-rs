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
    from_address: string | null;
    /** Whether alerts can really be sent, and if not, what is missing (src/support/alerts/mod.rs). */
    sender:
        | { state: 'no_aws_key' | 'not_set_up' | 'ready' }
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
    from_address,
    sender,
    send_error,
    checked_at,
    limits,
}: Props) {
    const [busy, setBusy] = useState(false);
    const isReady = sender.state === 'ready';
    const isWaiting = sender.state === 'unverified';

    // Notices by itself when Amazon SES has verified the domain.
    useEffect(() => {
        if (!isWaiting) {
            return;
        }
        const timer = window.setInterval(() => router.reload({ only: ['sender'] }), 30_000);

        return () => window.clearInterval(timer);
    }, [isWaiting]);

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
                {is_on && !isReady && (
                    <Callout variant="destructive" icon={<XCircle />} heading="Alerts can't reach you now">
                        They start again once the Console can send email.
                    </Callout>
                )}
                {sender.state === 'no_aws_key' && (
                    <Callout variant="warning" heading="AWS isn't connected here">
                        The Console&apos;s .env has no AWS key, so it can&apos;t send email.
                    </Callout>
                )}
                {sender.state === 'not_set_up' && (
                    <Callout variant="warning" heading="Set up the Console's email first">
                        Alerts are sent with the Console&apos;s own Email Service.{' '}
                        <TextLink href="/sites/console/email">Set it up on its Email page</TextLink>, as for any Site.
                    </Callout>
                )}
                {sender.state === 'unknown' && (
                    <Callout variant="warning" heading="Amazon SES couldn't say whether email can be sent">
                        {sender.reason} Reload this page to ask again.
                    </Callout>
                )}
                {sender.state === 'unverified' && (
                    <div className="space-y-3 rounded-xl border p-4">
                        <div className="flex flex-wrap items-center justify-between gap-2">
                            <Heading>Verify {sender.domain} first</Heading>
                            <Badge variant="amber">Not verified yet</Badge>
                        </div>
                        <Text>
                            Alerts can be turned on once Amazon SES has verified the domain they come from. This page
                            checks every 30 seconds.
                        </Text>
                        <DkimRecordsToAdd sending={sender} />
                    </div>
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
                                description={
                                    from_address
                                        ? `Alerts go to this address, from ${from_address}.`
                                        : 'Alerts go to this address.'
                                }
                                error={errors.email}
                            />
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
                            <Button type="submit" disabled={processing || !isReady}>
                                {is_on ? 'Save' : 'Turn on alerts'}
                            </Button>
                        </>
                    )}
                </Form>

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
