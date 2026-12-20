import { Text, TextLink } from '@/components/typography';

type SetupStatus = 'queued' | 'running' | 'succeeded' | 'failed' | null;

/**
 * Why a Service can't be set up yet when the Site's own setup hasn't succeeded, with a link to the
 * Site's page where that setup runs.
 */
export function SiteSetupNotice({
    service,
    site,
}: {
    service: string;
    site: { name: string; setup_status: SetupStatus };
}) {
    const sitePage = <TextLink href={`/sites/${site.name}`}>{site.name}'s page</TextLink>;

    if (site.setup_status === null) {
        return (
            <Text>
                {service} can be set up once the Site's setup is finished. This Site was made before the Console kept a
                record of setting Sites up, so press Finish setup on {sitePage}. It won't deploy again.
            </Text>
        );
    }

    if (site.setup_status === 'failed') {
        return (
            <Text>
                {service} can be set up once the Site's setup is finished. The setup failed; press Try again on{' '}
                {sitePage}.
            </Text>
        );
    }

    if (site.setup_status === 'queued' || site.setup_status === 'running') {
        return (
            <Text>
                {service} can be set up once the Site's setup is finished. It is running now; follow it on {sitePage}.
            </Text>
        );
    }

    return null;
}
