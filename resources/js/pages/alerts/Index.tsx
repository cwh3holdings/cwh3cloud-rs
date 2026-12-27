import { router } from '@inertiajs/react';
import { XCircle } from 'lucide-react';
import { useEffect } from 'react';

import { Callout } from '@/components/callout';
import { AppLayout } from '@/components/layouts';
import { panel, SectionHeader, Text, TextLink } from '@/components/typography';
import { Badge } from '@/components/ui/badge';
import { cn } from '@/lib/utils';
import { duration, timeAgo } from '@/lib/time';

const REFRESH_MS = 60_000;

/** An alert that fired (src/support/alerts/state.rs). Times are in seconds. */
type FiredAlert = {
    title: string;
    detail: string;
    path: string;
    since: number;
    opened_at: number;
    /** When the problem was gone, or null while it's open or when the checks couldn't tell. */
    over_at: number | null;
};

const ago = (seconds: number) => timeAgo(new Date(seconds * 1000).toISOString());

function AlertList({ alerts, isOpen }: { alerts: FiredAlert[]; isOpen: boolean }) {
    return (
        <ul className={cn(panel, 'divide-y divide-zinc-200 py-1 dark:divide-zinc-700')}>
            {alerts.map((alert) => (
                <li key={`${alert.title}-${alert.since}`} className="space-y-1 py-3 text-sm">
                    <div className="flex flex-wrap items-center gap-x-3 gap-y-1">
                        <TextLink href={alert.path} className="font-medium">
                            {alert.title}
                        </TextLink>
                        <Badge variant={isOpen ? 'red' : 'zinc'} className="ms-auto">
                            {isOpen ? 'Open' : 'Over'}
                        </Badge>
                    </div>
                    {alert.detail && <Text>{alert.detail}</Text>}
                    <Text className="text-xs">
                        <time
                            dateTime={new Date(alert.since * 1000).toISOString()}
                            title={new Date(alert.since * 1000).toLocaleString()}
                        >
                            Started {ago(alert.since)}
                        </time>
                        {alert.over_at !== null && ` · lasted ${duration(Math.max(1, alert.over_at - alert.since))}`}
                    </Text>
                </li>
            ))}
        </ul>
    );
}

export default function Alerts({
    is_on,
    can_send,
    email,
    open,
    past,
    send_error,
    checked_at,
}: {
    is_on: boolean;
    /** Whether Amazon SES would send an alert now. */
    can_send: boolean;
    email: string | null;
    open: FiredAlert[];
    past: FiredAlert[];
    send_error: string | null;
    checked_at: number | null;
}) {
    useEffect(() => {
        const timer = window.setInterval(() => router.reload(), REFRESH_MS);

        return () => window.clearInterval(timer);
    }, []);

    return (
        <AppLayout
            title="Alerts"
            description="Problems with the Shared Server and its Sites. Refreshes every minute."
            actions={<TextLink href="/alerts/settings">Alert settings</TextLink>}
        >
            <div className="flex flex-col gap-10">
                {!is_on && (
                    <Callout variant="warning" heading="Alerts aren't set up">
                        Problems show here, but nobody gets an email about them.{' '}
                        <TextLink href="/alerts/settings">Set up alerts</TextLink>
                    </Callout>
                )}
                {is_on && !can_send && (
                    <Callout variant="destructive" icon={<XCircle />} heading="Alerts can't be emailed now">
                        Problems still show here. <TextLink href="/alerts/settings">See what's missing</TextLink>
                    </Callout>
                )}
                {is_on && can_send && send_error && (
                    <Callout variant="destructive" icon={<XCircle />} heading="The last alert couldn't be emailed">
                        {send_error} The Console tries again every 5 minutes.
                    </Callout>
                )}

                <section className="space-y-4">
                    <SectionHeader title="Open now" />
                    {open.length > 0 ? (
                        <AlertList alerts={open} isOpen />
                    ) : (
                        <Text>{checked_at === null ? "The checks haven't run yet." : 'Nothing is wrong.'}</Text>
                    )}
                    <Text className="text-xs">
                        {checked_at !== null && `The checks last ran ${ago(checked_at)}. `}
                        {is_on && can_send && `Alerts are emailed to ${email}.`}
                    </Text>
                </section>

                <section className="space-y-4">
                    <SectionHeader title="Past alerts" />
                    {past.length > 0 ? (
                        <AlertList alerts={past} isOpen={false} />
                    ) : (
                        <Text>No alert has fired and ended yet.</Text>
                    )}
                </section>
            </div>
        </AppLayout>
    );
}
