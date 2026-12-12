import { AppLayout } from '@/components/layouts';
import { Card, CardContent, CardDescription, CardHeader, CardTitle } from '@/components/ui/card';

type Site = {
    name: string;
    repository: string;
    branch: string;
    domain: string;
    port: number;
    live_commit: string | null;
};

function Row({ label, children }: { label: string; children: React.ReactNode }) {
    return (
        <>
            <dt className="text-muted-foreground">{label}</dt>
            <dd>{children}</dd>
        </>
    );
}

export default function Show({ site, server_ip }: { site: Site; server_ip: string | null }) {
    return (
        <AppLayout title={site.name} description={`https://${site.domain}`}>
            <Card>
                <CardHeader>
                    <CardTitle>Point the domain at the Shared Server</CardTitle>
                    <CardDescription>
                        At your DNS provider, add this record. Caddy gets an HTTPS certificate once it resolves.
                    </CardDescription>
                </CardHeader>
                <CardContent>
                    <dl className="grid grid-cols-[auto_1fr] gap-x-8 gap-y-2 text-sm">
                        <Row label="Type">A</Row>
                        <Row label="Name">
                            <code>{site.domain}</code>
                        </Row>
                        <Row label="Value">
                            {server_ip ? <code>{server_ip}</code> : "The same IP address as the Console's domain"}
                        </Row>
                    </dl>
                </CardContent>
            </Card>

            <Card>
                <CardHeader>
                    <CardTitle>Site</CardTitle>
                </CardHeader>
                <CardContent>
                    <dl className="grid grid-cols-[auto_1fr] gap-x-8 gap-y-2 text-sm">
                        <Row label="Repository">
                            <a
                                href={`https://github.com/${site.repository}`}
                                target="_blank"
                                rel="noreferrer"
                                className="hover:underline"
                            >
                                {site.repository}
                            </a>
                        </Row>
                        <Row label="Branch">{site.branch}</Row>
                        <Row label="Local port">{site.port}</Row>
                        <Row label="Live">
                            {site.live_commit ?? 'Not deployed yet. Deploying from the Console comes next.'}
                        </Row>
                    </dl>
                </CardContent>
            </Card>
        </AppLayout>
    );
}
