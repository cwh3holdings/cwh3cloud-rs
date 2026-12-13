import { Link, router, usePage } from '@inertiajs/react';
import { useEffect } from 'react';

import { AppLayout } from '@/components/layouts';
import { Heading, panel, SectionHeader, Text, TextLink } from '@/components/typography';
import { Alert, AlertTitle } from '@/components/ui/alert';
import { Badge } from '@/components/ui/badge';
import { formatBytes } from '@/lib/bytes';
import { duration } from '@/lib/time';
import { cn } from '@/lib/utils';
import type { SharedProps } from '@/types/shared';

type Certificate = {
    issuer: string | null;
    valid_from: string;
    expires: string;
    covers_domain: boolean;
    state: 'valid' | 'renewal-overdue' | 'wrong-domain' | 'expired';
};

type DomainRow = {
    domain: string;
    site: string;
    redirect_to: string | null;
    certificate: Certificate | null;
};

type Props = {
    service: { state: string; since: string | null } | null;
    version: string | null;
    memory: number | null;
    acme_email: string | null;
    domains: DomainRow[];
};

type BadgeVariant = 'green' | 'amber' | 'red' | 'zinc';

const REFRESH_MS = 60_000;
const DAY_MS = 86_400_000;

function stateBadge(state: string | undefined): [BadgeVariant, string] {
    switch (state) {
        case 'active':
            return ['green', 'Running'];
        case 'activating':
        case 'reloading':
            return ['amber', 'Starting'];
        case 'failed':
            return ['red', 'Failed'];
        case 'inactive':
            return ['red', 'Stopped'];
        case 'missing':
            return ['zinc', 'Not installed'];
        default:
            return ['zinc', 'Unknown'];
    }
}

function certificateBadge(certificate: Certificate | null, running: boolean): [BadgeVariant, string] {
    if (certificate === null) {
        return running ? ['amber', 'None yet'] : ['zinc', 'Unknown'];
    }
    switch (certificate.state) {
        case 'valid':
            return ['green', 'Valid'];
        case 'renewal-overdue':
            return ['amber', 'Not renewed yet'];
        case 'wrong-domain':
            return ['red', 'Wrong Domain'];
        default:
            return ['red', 'Expired'];
    }
}

function expiry(certificate: Certificate): string {
    const days = Math.round((new Date(certificate.expires).getTime() - Date.now()) / DAY_MS);
    const date = new Date(certificate.expires).toLocaleDateString(undefined, { dateStyle: 'medium' });
    if (days < 0) {
        return `Expired ${date}`;
    }

    return `Expires ${date}, in ${days} ${days === 1 ? 'day' : 'days'}`;
}

function Stat({ label, value }: { label: string; value: string }) {
    return (
        <div className={cn(panel, 'space-y-1')}>
            <Text>{label}</Text>
            <Heading>{value}</Heading>
        </div>
    );
}

export default function Caddy({ service, version, memory, acme_email, domains }: Props) {
    const sites = new Set(usePage<SharedProps>().props.site_names);
    const running = service?.state === 'active';
    const [variant, label] = stateBadge(service?.state);
    const siteCount = new Set(domains.map((row) => row.site)).size;

    useEffect(() => {
        const timer = setInterval(() => router.reload(), REFRESH_MS);

        return () => clearInterval(timer);
    }, []);

    return (
        <AppLayout
            title="Caddy"
            description={
                <>
                    <TextLink href="/">Shared Server</TextLink>
                    {
                        ' · The web server in front of every Site. It answers on each Domain, gets its HTTPS certificate, and hands requests to the Site.'
                    }
                </>
            }
        >
            {service && ['inactive', 'failed'].includes(service.state) && (
                <Alert variant="destructive">
                    <AlertTitle>Caddy isn't running, so no Site can be reached.</AlertTitle>
                </Alert>
            )}

            <div className="grid gap-4 sm:grid-cols-2 xl:grid-cols-4">
                <div className={cn(panel, 'space-y-1')}>
                    <Text>State</Text>
                    <Badge variant={variant}>{label}</Badge>
                </div>
                <Stat label="Version" value={version ?? '—'} />
                <Stat
                    label="Running for"
                    value={
                        running && service?.since
                            ? duration(Math.max(1, Math.floor((Date.now() - new Date(service.since).getTime()) / 1000)))
                            : '—'
                    }
                />
                <Stat label="Memory" value={memory === null ? '—' : formatBytes(memory)} />
            </div>

            <section className="space-y-4">
                <div className="space-y-1">
                    <SectionHeader title="Domains and certificates" />
                    <Text>
                        Serving {siteCount} {siteCount === 1 ? 'Site' : 'Sites'} on {domains.length}{' '}
                        {domains.length === 1 ? 'Domain' : 'Domains'}. Caddy gets each certificate from Let's Encrypt
                        and renews it once a third of its lifetime is left.
                        {acme_email && ` Notices go to ${acme_email}.`}
                    </Text>
                </div>
                <ul className="space-y-3">
                    {domains.map((row) => {
                        const [certificateVariant, certificateLabel] = certificateBadge(row.certificate, running);

                        return (
                            <li key={row.domain} className={cn(panel, 'space-y-1')}>
                                <div className="flex flex-wrap items-center justify-between gap-2">
                                    <TextLink
                                        href={`https://${row.domain}`}
                                        target="_blank"
                                        rel="noreferrer"
                                        className="font-mono text-sm"
                                    >
                                        {row.domain}
                                    </TextLink>
                                    <Badge variant={certificateVariant}>{certificateLabel}</Badge>
                                </div>
                                <Text>
                                    {sites.has(row.site) ? (
                                        <Link href={`/sites/${row.site}`} className="underline underline-offset-4">
                                            {row.site}
                                        </Link>
                                    ) : (
                                        row.site
                                    )}
                                    {row.redirect_to && ` · Redirects to ${row.redirect_to}`}
                                    {row.certificate &&
                                        ` · ${expiry(row.certificate)}${row.certificate.issuer ? ` · ${row.certificate.issuer}` : ''}`}
                                </Text>
                            </li>
                        );
                    })}
                </ul>
            </section>
        </AppLayout>
    );
}
