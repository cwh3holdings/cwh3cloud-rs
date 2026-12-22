import { ServerUpdateFix, useServerUpdating } from '@/components/server-update';
import { TextLink } from '@/components/typography';

export type ServiceState = 'running' | 'restarting' | 'failed' | 'stopped' | 'idle' | 'off' | 'unknown';

/** Whether a Site's app and queue worker are running, or null while nothing is deployed. */
export type Services = { app: ServiceState; worker: ServiceState } | null;

export function isDown(state: ServiceState): boolean {
    return state === 'failed' || state === 'stopped';
}

/**
 * Whether the queue worker isn't running when it should be. A server update starts what starts a
 * Site's worker, so a stopped worker is no problem during one.
 */
export function isWorkerDown(services: Services, serverUpdating: boolean): boolean {
    return services?.worker === 'failed' || (services?.worker === 'stopped' && !serverUpdating);
}

/** A short label for the Dashboard's badge when the app or its worker isn't running, or null. */
export function servicesBadge(services: Services, serverUpdating: boolean): ['red' | 'amber', string] | null {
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
    if (isWorkerDown(services, serverUpdating)) {
        return ['amber', 'Queue worker down'];
    }
    return null;
}

/** What's wrong with the Site's app or queue worker, and how to get it running, or null when nothing is. */
export function ServicesProblem({ siteName, services }: { siteName: string; services: Services }) {
    const serverUpdating = useServerUpdating();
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
    if (isWorkerDown(services, serverUpdating)) {
        return siteName === 'console' ? (
            <>
                The Console's own queue worker isn't running, so Deployments and Site setups are waiting.{' '}
                <ServerUpdateFix />
            </>
        ) : (
            <>
                The server's queue checker, which starts the worker when there are jobs, isn't running, so queued jobs
                are waiting. <ServerUpdateFix />
            </>
        );
    }
    return null;
}
