import { router, usePage } from '@inertiajs/react';
import { Loader2 } from 'lucide-react';
import { useEffect } from 'react';

import { Callout } from '@/components/callout';
import { TextLink } from '@/components/typography';
import type { SharedProps } from '@/types/shared';

/** How often a page asks whether the server update has ended. */
const CHECK_MS = 3_000;

/** Whether a server update is running, or about to start by itself after the Console updated. */
export function useServerUpdating(): boolean {
    return usePage<SharedProps>().props.server_updating;
}

/**
 * Shown on every page while the server is updated. It asks with a plain request, which can fail
 * quietly while the Console restarts, then reloads the page's data once the update has ended.
 */
export function ServerUpdatingNotice() {
    const updating = useServerUpdating();

    useEffect(() => {
        if (!updating) {
            return;
        }
        const timer = window.setInterval(() => {
            fetch('/server/updates/updating', { headers: { accept: 'application/json' } })
                .then((response) => (response.ok ? response.json() : null))
                .then((answer: { updating: boolean } | null) => {
                    if (answer?.updating === false) {
                        router.reload();
                    }
                })
                .catch(() => undefined);
        }, CHECK_MS);

        return () => window.clearInterval(timer);
    }, [updating]);

    if (!updating) {
        return null;
    }

    return (
        <Callout icon={<Loader2 className="animate-spin" />} heading="The server is being updated">
            This finishes by itself, and this page then refreshes. Sites keep running. The Console may stop answering
            for a few seconds near the end.
        </Callout>
    );
}

/** What gets something the server's setup brings working: nothing while an update is on its way, or Update server. */
export function ServerUpdateFix() {
    if (useServerUpdating()) {
        return <>The server is being updated now, which may fix this by itself.</>;
    }

    return (
        <>
            Press <strong>Update server</strong> on the <TextLink href="/server/updates">Updates page</TextLink>.
        </>
    );
}
