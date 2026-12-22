import { TextLink } from '@/components/typography';

export type ServiceState = 'running' | 'restarting' | 'failed' | 'stopped' | 'idle' | 'off' | 'unknown';

/** Whether a Site's app and queue worker are running, or null while nothing is deployed. */
export type Services = { app: ServiceState; worker: ServiceState } | null;

export function isDown(state: ServiceState): boolean {
    return state === 'failed' || state === 'stopped';
}

/** A short label for the Dashboard's badge when the app or its worker isn't running, or null. */
export function servicesBadge(services: Services): ['red' | 'amber', string] | null {
    if (!services) {
        return null;
    }
    if (services.app === 'failed') {
        return ['red', 'App crashed'];
    }
    if (services.app === 'stopped') {
        return ['red', 'App not running'];
    }
    if (services.app === 'restarting') {
        return ['amber', 'App restarting'];
    }
    if (isDown(services.worker)) {
        return ['amber', 'Queue worker down'];
    }
    return null;
}

/** What's wrong with the Site's app or queue worker, and how to get it running, or null when nothing is. */
export function ServicesProblem({ siteName, services }: { siteName: string; services: Services }) {
    if (!services) {
        return null;
    }
    const logs = <TextLink href={`/sites/${siteName}/logs`}>Logs page</TextLink>;

    if (services.app === 'failed') {
        return (
            <>
                The app kept crashing, so the server stopped restarting it. The {logs} shows why. Deploying again starts
                it.
            </>
        );
    }
    if (services.app === 'stopped') {
        return <>The app isn't running, and the server isn't restarting it. Deploying again starts it.</>;
    }
    if (services.worker === 'failed') {
        return (
            <>
                The queue worker kept crashing, so queued jobs are waiting. The {logs} shows why. The server tries it
                again every few minutes, and right after a Deployment.
            </>
        );
    }
    if (services.worker === 'stopped') {
        return (
            <>
                The server's queue checker, which starts the worker when there are jobs, isn't running, so queued jobs
                are waiting. <strong>Update server</strong> on the{' '}
                <TextLink href="/server/updates">Updates page</TextLink> starts it again.
            </>
        );
    }
    return null;
}
