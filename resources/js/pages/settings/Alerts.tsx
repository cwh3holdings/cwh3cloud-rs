import { Form, router } from '@inertiajs/react';
import { XCircle } from 'lucide-react';
import { useState } from 'react';

import { Callout } from '@/components/callout';
import { CopyBlock } from '@/components/copy-block';
import { FormField } from '@/components/form-field';
import { SettingsLayout } from '@/components/settings-layout';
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
    /** Whether SES may send from the domain yet, or null when it can't be asked. */
    is_verified: boolean | null;
    is_configured: boolean;
    /** What to paste into CloudShell, only when AWS refused the setup for lack of a permission. */
    permission_commands: string | null;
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
                You get one email when a problem starts, one a day while it lasts, and one when it&apos;s over. Open
                alerts show on the Dashboard too.
            </Text>
        </div>
    );
}

export default function Alerts({
    is_on,
    email,
    outside_check_url,
    tested_at,
    from_address,
    is_verified,
    is_configured,
    permission_commands,
    send_error,
    checked_at,
    limits,
}: Props) {
    const [busy, setBusy] = useState(false);
    const visit = { preserveScroll: true, onStart: () => setBusy(true), onFinish: () => setBusy(false) };

    return (
        <SettingsLayout heading="Alerts" subheading="Get an email when the Shared Server or a Site has a problem">
            <div className="my-6 space-y-8">
                {!is_configured && (
                    <Callout variant="warning" heading="AWS isn't connected here">
                        The Console&apos;s .env has no AWS key, so it can&apos;t send email.
                    </Callout>
                )}
                {send_error && (
                    <Callout variant="destructive" icon={<XCircle />} heading="The last alert couldn't be emailed">
                        {send_error} The Console tries again every 5 minutes.
                    </Callout>
                )}

                <Form action="/settings/alerts" method="put" className="w-full space-y-6">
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
                            <Button type="submit" disabled={processing}>
                                {is_on ? 'Save' : 'Turn on alerts'}
                            </Button>
                        </>
                    )}
                </Form>

                {permission_commands && (
                    <div className="space-y-3">
                        <Heading>Let the Console send email</Heading>
                        <Text>
                            The Console&apos;s AWS user isn&apos;t allowed to set up email, so alerts can&apos;t be sent
                            yet. Open{' '}
                            <TextLink
                                href="https://console.aws.amazon.com/cloudshell/home"
                                target="_blank"
                                rel="noreferrer"
                            >
                                AWS CloudShell
                            </TextLink>
                            , paste this and press Enter. Then send a test. It only allows sending from alerts@
                            addresses.
                        </Text>
                        <CopyBlock text={permission_commands} />
                    </div>
                )}

                {is_on && (
                    <div className="space-y-3 rounded-xl border p-4">
                        <div className="flex flex-wrap items-center justify-between gap-2">
                            <Heading>Sending</Heading>
                            {is_verified === true && <Badge variant="green">Domain verified</Badge>}
                            {is_verified === false && <Badge variant="amber">Waiting for DNS</Badge>}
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
                                disabled={busy || !is_configured}
                                onClick={() => router.post('/settings/alerts/test', {}, visit)}
                            >
                                Send a test
                            </Button>
                            <Button
                                size="sm"
                                variant="outline"
                                disabled={busy}
                                onClick={() => router.delete('/settings/alerts', visit)}
                            >
                                Turn off emails
                            </Button>
                        </div>
                    </div>
                )}

                <Rules limits={limits} />
            </div>
        </SettingsLayout>
    );
}
