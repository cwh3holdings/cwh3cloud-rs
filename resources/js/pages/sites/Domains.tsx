import { Link, router, useForm } from '@inertiajs/react';
import { LoaderCircle } from 'lucide-react';
import { useEffect, useState } from 'react';

import { type DomainProgress, DomainProgressDetail, TONE_BADGES } from '@/components/domain-status';
import { AppLayout } from '@/components/layouts';
import { SectionHeader, Text, TextLink } from '@/components/typography';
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
import { useDomainProgress } from '@/hooks/use-domain-progress';

type Props = {
    site: {
        name: string;
        domain: string;
        aliases: string[];
        redirect_domains: string[];
        setup_status: 'queued' | 'running' | 'succeeded' | 'failed' | null;
    };
    server_ip: string | null;
    is_busy: boolean;
    is_console: boolean;
    /** Whether the Console still needs a name before its main Domain can change. */
    needs_name: boolean;
    certificates: { domain: string; certificate: { state: CertificateState } | null }[];
    statuses: DomainProgress[];
};

type CertificateState = 'valid' | 'renewal-overdue' | 'wrong-domain' | 'expired';

type Role = 'redirect' | 'serve';

function DomainLink({ domain, status }: { domain: string; status: DomainProgress | undefined }) {
    if (status?.step === 'dns') {
        // Opened too early, the visitor's own computer remembers that the Domain doesn't exist.
        return <span className="truncate font-medium">{domain}</span>;
    }

    return (
        <TextLink href={`https://${domain}`} target="_blank" rel="noreferrer" className="truncate">
            {domain}
        </TextLink>
    );
}

/** The certificate Caddy serves for a Domain, or how far the Domain has come, linking to its Certificate page. */
function CertificateBadge({
    site,
    domain,
    certificates,
    status,
}: {
    site: Props['site'];
    domain: string;
    certificates: Props['certificates'];
    status: DomainProgress | undefined;
}) {
    const state = certificates.find((row) => row.domain === domain)?.certificate?.state;
    const [variant, label]: ['green' | 'amber' | 'red' | 'blue', string] =
        state === 'renewal-overdue'
            ? ['amber', 'Certificate not renewed']
            : state === 'expired'
              ? ['red', 'Certificate expired']
              : state === 'wrong-domain'
                ? ['red', 'Wrong certificate']
                : state === 'valid' || status?.step === 'site'
                  ? ['green', 'Certificate valid']
                  : status
                    ? [TONE_BADGES[status.tone], status.label]
                    : ['red', 'No certificate'];

    return (
        <Link
            href={`/sites/${site.name}/domains/${encodeURIComponent(domain)}/certificate`}
            title="Certificate details"
        >
            <Badge variant={variant}>
                {variant === 'blue' && <LoaderCircle className="animate-spin" />}
                {label}
            </Badge>
        </Link>
    );
}

/** Under a Domain that has no certificate yet: what is happening, or what it needs. */
function Progress({ status }: { status: DomainProgress | undefined }) {
    return status && status.step !== 'site' ? (
        <div className="basis-full space-y-1.5" aria-live="polite">
            <DomainProgressDetail status={status} />
        </div>
    ) : null;
}

function Remove({
    site,
    domain,
    what,
    disabled,
}: {
    site: Props['site'];
    domain: string;
    what: string;
    disabled: boolean;
}) {
    return (
        <AlertDialog>
            <AlertDialogTrigger asChild>
                <Button variant="ghost" size="sm" disabled={disabled}>
                    Remove
                </Button>
            </AlertDialogTrigger>
            <AlertDialogContent>
                <AlertDialogHeader>
                    <AlertDialogTitle>
                        Stop {domain} {what}?
                    </AlertDialogTitle>
                    <AlertDialogDescription>
                        Its DNS record stays where it is, in Route 53 or at your DNS provider; delete it there if you no
                        longer need it.
                    </AlertDialogDescription>
                </AlertDialogHeader>
                <AlertDialogFooter>
                    <AlertDialogCancel>Cancel</AlertDialogCancel>
                    <AlertDialogAction
                        onClick={() =>
                            router.delete(`/sites/${site.name}/domains/${encodeURIComponent(domain)}`, {
                                preserveScroll: true,
                            })
                        }
                    >
                        Remove
                    </AlertDialogAction>
                </AlertDialogFooter>
            </AlertDialogContent>
        </AlertDialog>
    );
}

function MakeMain({
    site,
    domain,
    isConsole,
    disabled,
    onError,
}: {
    site: Props['site'];
    domain: string;
    isConsole: boolean;
    disabled: boolean;
    onError: (message: string | null) => void;
}) {
    return (
        <AlertDialog>
            <AlertDialogTrigger asChild>
                <Button variant="outline" size="sm" className="ms-auto" disabled={disabled}>
                    Make main
                </Button>
            </AlertDialogTrigger>
            <AlertDialogContent>
                <AlertDialogHeader>
                    <AlertDialogTitle>Make {domain} the main Domain?</AlertDialogTitle>
                    <AlertDialogDescription asChild>
                        <div className="space-y-2">
                            <p>
                                {site.domain} keeps serving the Site until you remove it, and the Domains that redirect
                                go to {domain} instead.
                            </p>
                            {isConsole ? (
                                <>
                                    <p>
                                        The Console restarts, and its links use {domain}. Sign in there with your
                                        password and two-factor code. Set up Email again to send alerts from it.
                                    </p>
                                    <p>
                                        Passkeys only work on the domain they were added on, so add yours again under
                                        Settings → Security. Connect Claude and other apps again at{' '}
                                        {`https://${domain}/mcp`}.
                                    </p>
                                </>
                            ) : (
                                <p>
                                    If APP_URL in the Site's .env is {`https://${site.domain}`}, it changes to{' '}
                                    {`https://${domain}`} and the Site restarts to read it. Other settings that name{' '}
                                    {site.domain} stay as they are; the Site page lists how many there are.
                                </p>
                            )}
                        </div>
                    </AlertDialogDescription>
                </AlertDialogHeader>
                <AlertDialogFooter>
                    <AlertDialogCancel>Cancel</AlertDialogCancel>
                    <AlertDialogAction
                        onClick={() =>
                            router.put(
                                `/sites/${site.name}/main-domain`,
                                { domain },
                                {
                                    preserveScroll: true,
                                    onStart: () => onError(null),
                                    onError: (errors) => onError(errors.domain ?? null),
                                },
                            )
                        }
                    >
                        Make main
                    </AlertDialogAction>
                </AlertDialogFooter>
            </AlertDialogContent>
        </AlertDialog>
    );
}

export default function Domains({ site, server_ip, is_busy, is_console, needs_name, certificates, statuses }: Props) {
    const [mainError, setMainError] = useState<string | null>(null);

    useEffect(() => {
        if (!is_busy) {
            return;
        }
        const timer = window.setInterval(
            () => router.reload({ only: ['site', 'is_busy', 'certificates', 'statuses'] }),
            3000,
        );
        return () => window.clearInterval(timer);
    }, [is_busy]);

    const domains = useDomainProgress(site.name, statuses);
    const progress = (domain: string) => domains.find((status) => status.domain === domain);

    const form = useForm<{ domain: string; role: Role }>({ domain: '', role: 'redirect' });
    const roles: { value: Role; label: string; description: string }[] = [
        {
            value: 'redirect',
            label: `Redirect to ${site.domain}`,
            description: `Keeps the path, so /about goes to ${site.domain}/about.`,
        },
        { value: 'serve', label: 'Serve this Site', description: 'The Site answers on this Domain too.' },
    ];

    return (
        <AppLayout
            title="Domains"
            description={
                <>
                    <TextLink href={`/sites/${site.name}`}>{site.name}</TextLink>
                    {
                        ' · Adding a Domain points it at the Shared Server in Route 53 and gets it an HTTPS certificate. The Site is not deployed again.'
                    }
                </>
            }
        >
            {(site.setup_status === 'queued' || site.setup_status === 'running') && (
                <Alert>
                    <AlertTitle>Updating this Site's Domains. The Site page shows the progress.</AlertTitle>
                </Alert>
            )}
            {site.setup_status === 'failed' && (
                <Alert variant="destructive">
                    <AlertTitle>
                        The last change to the Domains failed. The Site page shows what went wrong and can try again.
                    </AlertTitle>
                </Alert>
            )}

            {needs_name && (
                <Alert>
                    <AlertTitle>Name this Console before you change its main Domain.</AlertTitle>
                    <AlertDescription>
                        <p>
                            Its things in AWS are marked with {site.domain} until it has a name.{' '}
                            <TextLink href="/server/name">Name this Console</TextLink>
                        </p>
                    </AlertDescription>
                </Alert>
            )}

            {mainError && (
                <Alert variant="destructive">
                    <AlertTitle>{mainError}</AlertTitle>
                </Alert>
            )}

            <div className="divide-y divide-zinc-200 rounded-xl border border-zinc-200 dark:divide-zinc-700 dark:border-zinc-700">
                <div className="flex flex-wrap items-center gap-3 px-4 py-3">
                    <DomainLink domain={site.domain} status={progress(site.domain)} />
                    <Badge variant="green">Main</Badge>
                    <CertificateBadge
                        site={site}
                        domain={site.domain}
                        certificates={certificates}
                        status={progress(site.domain)}
                    />
                    <Progress status={progress(site.domain)} />
                </div>
                {site.aliases.map((domain) => (
                    <div key={`serve-${domain}`} className="flex flex-wrap items-center gap-3 px-4 py-3">
                        <DomainLink domain={domain} status={progress(domain)} />
                        <Text>Serves this Site</Text>
                        <CertificateBadge
                            site={site}
                            domain={domain}
                            certificates={certificates}
                            status={progress(domain)}
                        />
                        <MakeMain
                            site={site}
                            domain={domain}
                            isConsole={is_console}
                            disabled={is_busy || needs_name}
                            onError={setMainError}
                        />
                        <Remove site={site} domain={domain} what="answering for this Site" disabled={is_busy} />
                        <Progress status={progress(domain)} />
                    </div>
                ))}
                {site.redirect_domains.map((domain) => (
                    <div key={`redirect-${domain}`} className="flex flex-wrap items-center gap-3 px-4 py-3">
                        <DomainLink domain={domain} status={progress(domain)} />
                        <Text>Redirects to {site.domain}</Text>
                        <CertificateBadge
                            site={site}
                            domain={domain}
                            certificates={certificates}
                            status={progress(domain)}
                        />
                        <MakeMain
                            site={site}
                            domain={domain}
                            isConsole={is_console}
                            disabled={is_busy || needs_name}
                            onError={setMainError}
                        />
                        <Remove site={site} domain={domain} what="redirecting to this Site" disabled={is_busy} />
                        <Progress status={progress(domain)} />
                    </div>
                ))}
            </div>

            <form
                className="max-w-lg space-y-4"
                onSubmit={(event) => {
                    event.preventDefault();
                    form.post(`/sites/${site.name}/domains`, {
                        preserveScroll: true,
                        onSuccess: () => form.reset(),
                    });
                }}
            >
                <div className="space-y-2">
                    <Label htmlFor="domain">Add a Domain</Label>
                    <Input
                        id="domain"
                        value={form.data.domain}
                        onChange={(event) => form.setData('domain', event.target.value)}
                        placeholder="www.example.com"
                        autoComplete="off"
                        aria-invalid={form.errors.domain ? true : undefined}
                        required
                    />
                    {form.errors.domain && <p className="text-sm text-destructive">{form.errors.domain}</p>}
                </div>
                <fieldset className="space-y-3">
                    {roles.map((role) => (
                        <label key={role.value} className="flex cursor-pointer gap-3">
                            <input
                                type="radio"
                                name="role"
                                value={role.value}
                                checked={form.data.role === role.value}
                                onChange={() => form.setData('role', role.value)}
                                className="mt-1"
                            />
                            <span>
                                <span className="block text-sm font-medium">{role.label}</span>
                                <span className="block text-sm text-zinc-500 dark:text-zinc-400">
                                    {role.description}
                                </span>
                            </span>
                        </label>
                    ))}
                </fieldset>
                <Button type="submit" disabled={form.processing || is_busy}>
                    Add Domain
                </Button>
            </form>

            <div className="space-y-3">
                <SectionHeader title="DNS" />
                <Text>
                    Each Domain needs this A record at your DNS provider. When the Console has an AWS key and a Route 53
                    hosted zone holds the Domain, the Console adds that record itself; it never changes a record that
                    points somewhere else. Caddy gets the HTTPS certificate once it resolves.
                </Text>
                <div className="overflow-x-auto">
                    <table className="w-full text-left text-sm">
                        <thead className="text-zinc-500 dark:text-zinc-400">
                            <tr>
                                <th className="py-1 pe-4 font-normal">Type</th>
                                <th className="py-1 pe-4 font-normal">Name</th>
                                <th className="py-1 font-normal">Value</th>
                            </tr>
                        </thead>
                        <tbody>
                            {[site.domain, ...site.aliases, ...site.redirect_domains].map((domain) => (
                                <tr key={domain}>
                                    <td className="py-1 pe-4">A</td>
                                    <td className="py-1 pe-4 font-mono text-xs">{domain}</td>
                                    <td className={server_ip ? 'py-1 font-mono text-xs' : 'py-1'}>
                                        {server_ip ?? "The same IP address as the Console's Domain"}
                                    </td>
                                </tr>
                            ))}
                        </tbody>
                    </table>
                </div>
            </div>
        </AppLayout>
    );
}
