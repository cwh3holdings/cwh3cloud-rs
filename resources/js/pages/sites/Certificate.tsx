import { router } from '@inertiajs/react';
import { LoaderCircle, RefreshCw } from 'lucide-react';
import { useEffect, useRef, useState } from 'react';

import { Callout } from '@/components/callout';
import { type DomainProgress, DomainProgressDetail, TONE_BADGES } from '@/components/domain-status';
import { AppLayout } from '@/components/layouts';
import { panel, SectionHeader, Text, TextLink } from '@/components/typography';
import { Badge } from '@/components/ui/badge';
import { Button } from '@/components/ui/button';
import { useDomainProgress } from '@/hooks/use-domain-progress';
import { cn } from '@/lib/utils';

type Certificate = {
    issuer: string | null;
    valid_from: string;
    expires: string;
    covers_domain: boolean;
    state: 'valid' | 'renewal-overdue' | 'wrong-domain' | 'expired';
};

type Answer = 'allowed' | 'unknown_domain' | 'dns_elsewhere';

type Ask = {
    id: number;
    answer: Answer;
    times: number;
    last_asked_at: string;
    created_at: string;
};

type LogLine = {
    at: string;
    level: string;
    logger: string;
    message: string;
    error: string | null;
};

type Props = {
    site: { name: string; domain: string };
    domain: string;
    role: 'main' | 'serve' | 'redirect';
    caddy_state: string | null;
    certificate: Certificate | null;
    dns: { addresses: string[] | null; server: string[]; points_here: boolean };
    answer: Answer;
    /** How far the Domain has come. */
    statuses: DomainProgress[];
    ask_url: string | null;
    ask_check: { status: number | null; error: string | null } | null;
    asks: Ask[];
    log: LogLine[] | null;
};

type Variant = 'green' | 'amber' | 'red' | 'zinc';

const ANSWERS: Record<Answer, [Variant, string]> = {
    allowed: ['green', 'Allowed'],
    dns_elsewhere: ['amber', "Refused: DNS doesn't point here yet"],
    unknown_domain: ['red', 'Refused: no Site has this Domain'],
};

function when(iso: string): string {
    return new Date(iso).toLocaleString(undefined, { dateStyle: 'medium', timeStyle: 'short' });
}

function list(addresses: string[]): string {
    return addresses.length === 0 ? 'nothing' : addresses.join(', ');
}

/** The status the ask route should give for the Console's own answer. */
function expectedStatus(answer: Answer): number {
    return answer === 'allowed' ? 200 : 403;
}

/** One sentence on why the Domain has a certificate or not, from the checks below it. */
function verdict(
    props: Props,
    status: DomainProgress,
): { variant: 'success' | 'warning' | 'destructive' | 'zinc'; heading: string; body?: React.ReactNode } {
    const { certificate, caddy_state, answer, ask_check } = props;
    if (certificate?.state === 'valid') {
        return { variant: 'success', heading: 'Caddy serves a valid certificate for this Domain.' };
    }
    if (certificate) {
        return {
            variant: 'destructive',
            heading:
                certificate.state === 'expired'
                    ? 'The certificate Caddy serves has expired.'
                    : certificate.state === 'wrong-domain'
                      ? 'The certificate Caddy serves is for another Domain.'
                      : "Caddy hasn't renewed this certificate, and less than a sixth of its lifetime is left.",
            body: 'The newest lines Caddy logged below say why.',
        };
    }
    if (caddy_state !== 'active') {
        return { variant: 'destructive', heading: "Caddy isn't running, so no certificate is served." };
    }
    if (ask_check && ask_check.status !== expectedStatus(answer)) {
        return {
            variant: 'destructive',
            heading: ask_check.status
                ? `The Console's ask route answered HTTP ${ask_check.status}, so Caddy is refused a certificate.`
                : "The Console's ask route didn't answer, so Caddy is refused a certificate.",
            body:
                ask_check.error ??
                `The Console's own rules say "${ANSWERS[answer][1]}", which is HTTP ${expectedStatus(answer)}. Something in front of the route turned the question away before those rules ran.`,
        };
    }
    return {
        variant: status.tone === 'error' ? 'destructive' : status.tone === 'progress' ? 'zinc' : 'warning',
        heading: status.label,
        body: <DomainProgressDetail status={status} />,
    };
}

function Row({ label, children }: { label: string; children: React.ReactNode }) {
    return (
        <div className="grid gap-1 py-2 sm:grid-cols-[12rem_1fr]">
            <Text className="font-medium">{label}</Text>
            <div className="text-sm">{children}</div>
        </div>
    );
}

export default function Certificate(props: Props) {
    const { site, domain, role, caddy_state, certificate, dns, answer, ask_url, ask_check, asks, log } = props;
    const [checking, setChecking] = useState(false);
    const status =
        useDomainProgress(site.name, props.statuses).find((row) => row.domain === domain) ?? props.statuses[0];
    const stage = useRef(status.stage);
    // The checks below are read once per load, so they're read again when the Domain moves on.
    useEffect(() => {
        if (stage.current !== status.stage) {
            stage.current = status.stage;
            router.reload();
        }
    }, [status.stage]);
    const summary = verdict(props, status);
    const [answerVariant, answerLabel] = ANSWERS[answer];

    return (
        <AppLayout
            title={domain}
            description={
                <>
                    <TextLink href={`/sites/${site.name}`}>{site.name}</TextLink>
                    {' · '}
                    <TextLink href={`/sites/${site.name}/domains`}>Domains</TextLink>
                    {' · The HTTPS certificate, and every check that says why it has one or not.'}
                </>
            }
        >
            <Callout
                variant={summary.variant}
                icon={summary.variant === 'zinc' && <LoaderCircle className="animate-spin" />}
                heading={summary.heading}
            >
                {summary.body}
            </Callout>

            <div>
                <Button
                    variant="outline"
                    size="sm"
                    disabled={checking}
                    onClick={() =>
                        router.reload({ onStart: () => setChecking(true), onFinish: () => setChecking(false) })
                    }
                >
                    <RefreshCw className={cn(checking && 'animate-spin')} />
                    Check again
                </Button>
            </div>

            <section className="space-y-2">
                <SectionHeader title="Checks" />
                <div className={cn(panel, 'divide-y divide-zinc-200 py-1 dark:divide-zinc-700')}>
                    <Row label="Role">
                        {role === 'main'
                            ? 'Main Domain'
                            : role === 'serve'
                              ? 'Serves this Site'
                              : `Redirects to ${site.domain}`}
                    </Row>
                    <Row label="Certificate">
                        {certificate ? (
                            <span className="space-x-2">
                                <Badge variant={certificate.state === 'valid' ? 'green' : 'red'}>
                                    {certificate.state === 'valid'
                                        ? 'Valid'
                                        : certificate.state === 'expired'
                                          ? 'Expired'
                                          : certificate.state === 'wrong-domain'
                                            ? 'Wrong Domain'
                                            : 'Not renewed yet'}
                                </Badge>
                                <span>
                                    {certificate.issuer ?? 'Unknown issuer'} · issued {when(certificate.valid_from)} ·
                                    expires {when(certificate.expires)}
                                </span>
                            </span>
                        ) : (
                            <Badge variant={TONE_BADGES[status.tone]}>None yet</Badge>
                        )}
                    </Row>
                    <Row label="Caddy">
                        <Badge variant={caddy_state === 'active' ? 'green' : 'red'}>
                            {caddy_state === 'active' ? 'Running' : (caddy_state ?? 'Unknown')}
                        </Badge>
                    </Row>
                    <Row label="DNS">
                        <Badge variant={dns.points_here ? 'green' : 'amber'}>
                            {dns.points_here
                                ? 'Points here'
                                : dns.addresses === null
                                  ? 'Unknown'
                                  : dns.addresses.length === 0
                                    ? 'No record found'
                                    : 'Points elsewhere'}
                        </Badge>{' '}
                        {dns.addresses === null
                            ? "DNS didn't answer."
                            : dns.addresses.length === 0
                              ? `This server is ${list(dns.server)}.`
                              : `Resolves to ${list(dns.addresses)}. This server is ${list(dns.server)}.`}
                    </Row>
                    <Row label="Console's answer">
                        <Badge variant={answerVariant}>{answerLabel}</Badge> What the Console answers when Caddy asks
                        whether it may get this Domain a certificate.
                    </Row>
                    <Row label="Ask route">
                        {ask_check === null ? (
                            <span>
                                The Caddyfile has no <code>on_demand_tls</code> ask address, so Caddy doesn't ask.
                            </span>
                        ) : (
                            <span>
                                <Badge variant={ask_check.status === expectedStatus(answer) ? 'green' : 'red'}>
                                    {ask_check.status ? `HTTP ${ask_check.status}` : 'No answer'}
                                </Badge>{' '}
                                {ask_check.status === expectedStatus(answer)
                                    ? 'Asked just now the way Caddy asks; the answer matches.'
                                    : (ask_check.error ??
                                      `Asked just now the way Caddy asks; expected HTTP ${expectedStatus(answer)}.`)}{' '}
                                {ask_url && <code className="text-xs text-zinc-500">{ask_url}</code>}
                            </span>
                        )}
                    </Row>
                </div>
            </section>

            <section className="space-y-2">
                <SectionHeader title="Caddy's questions" />
                <Text>
                    Each time Caddy has no certificate for this Domain, it asks the Console whether it may get one.
                    Caddy logs these only at debug level, so the Console keeps them here for 30 days. A question that
                    never reached the Console's ask route isn't listed.
                </Text>
                {asks.length === 0 ? (
                    <Text>None in the last 30 days.</Text>
                ) : (
                    <div className="overflow-x-auto">
                        <table className="w-full text-left text-sm">
                            <thead className="text-zinc-500 dark:text-zinc-400">
                                <tr>
                                    <th className="py-1 pe-4 font-normal">Answer</th>
                                    <th className="py-1 pe-4 font-normal">Times</th>
                                    <th className="py-1 pe-4 font-normal">First</th>
                                    <th className="py-1 font-normal">Last</th>
                                </tr>
                            </thead>
                            <tbody>
                                {asks.map((ask) => (
                                    <tr key={ask.id}>
                                        <td className="py-1 pe-4">
                                            <Badge variant={ANSWERS[ask.answer][0]}>{ANSWERS[ask.answer][1]}</Badge>
                                        </td>
                                        <td className="py-1 pe-4">{ask.times}</td>
                                        <td className="py-1 pe-4">{when(ask.created_at)}</td>
                                        <td className="py-1">{when(ask.last_asked_at)}</td>
                                    </tr>
                                ))}
                            </tbody>
                        </table>
                    </div>
                )}
            </section>

            <section className="space-y-2">
                <SectionHeader title="Caddy's log" />
                <Text>What Caddy logged about this Domain's certificate in the last 30 days, newest first.</Text>
                {log === null ? (
                    <Text className="text-red-500 dark:text-red-400">
                        The Console couldn't read Caddy's log. Check that <code>/opt/cwh3/bin/cwh3-caddy-log</code> is
                        installed on the server.
                    </Text>
                ) : log.length === 0 ? (
                    <Text>Nothing logged for this Domain.</Text>
                ) : (
                    <ul className="space-y-2">
                        {log.map((line, index) => (
                            <li key={index} className={cn(panel, 'space-y-1 py-2')}>
                                <div className="flex flex-wrap items-center gap-2 text-sm">
                                    <Badge
                                        variant={
                                            line.level === 'error' ? 'red' : line.level === 'warn' ? 'amber' : 'zinc'
                                        }
                                    >
                                        {line.level || 'info'}
                                    </Badge>
                                    <span>{line.message}</span>
                                    <span className="text-zinc-500 dark:text-zinc-400">
                                        {when(line.at)} · {line.logger}
                                    </span>
                                </div>
                                {line.error && (
                                    <p className="font-mono text-xs break-words text-red-600 dark:text-red-400">
                                        {line.error}
                                    </p>
                                )}
                            </li>
                        ))}
                    </ul>
                )}
            </section>
        </AppLayout>
    );
}
