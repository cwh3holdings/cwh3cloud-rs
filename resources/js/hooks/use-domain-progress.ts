import { useEffect, useState } from 'react';

import type { DomainProgress } from '@/components/domain-status';

/**
 * A Site's Domains, asked for again by themselves while one of them is still on its way, and left
 * alone once they are settled. A hidden tab doesn't ask.
 */
export function useDomainProgress(site: string, loaded: DomainProgress[]): DomainProgress[] {
    const [fresh, setFresh] = useState({ loaded, domains: loaded });
    // What the page itself loaded since is newer.
    const domains = fresh.loaded === loaded ? fresh.domains : loaded;

    const waits = domains.flatMap(({ check_again }) => (check_again === null ? [] : [check_again]));
    const seconds = waits.length > 0 ? Math.min(...waits) : null;

    useEffect(() => {
        if (seconds === null) {
            return;
        }
        const controller = new AbortController();
        let timer: number;
        const ask = () => {
            if (document.hidden) {
                wait();
                return;
            }
            fetch(`/sites/${site}/domains/progress`, {
                headers: { accept: 'application/json' },
                signal: controller.signal,
            })
                .then((response) => (response.ok ? response.json() : Promise.reject(new Error())))
                // The new answer runs this effect again, which waits for the next one.
                .then((answer: DomainProgress[]) => setFresh({ loaded, domains: answer }))
                // The Console may be restarting.
                .catch(() => {
                    if (!controller.signal.aborted) {
                        wait();
                    }
                });
        };
        const wait = () => {
            timer = window.setTimeout(ask, seconds * 1000);
        };
        wait();

        return () => {
            controller.abort();
            window.clearTimeout(timer);
        };
    }, [site, loaded, seconds, fresh]);

    return domains;
}
