import { Globe } from 'lucide-react';
import { useState } from 'react';

/**
 * The Site's own favicon, loaded from its main Domain, or the generic globe when the Site has no
 * Domain yet or its Domain doesn't answer with an image.
 */
export function SiteIcon({ domain }: { domain: string }) {
    const [failedDomain, setFailedDomain] = useState<string | null>(null);

    if (domain === '' || failedDomain === domain) {
        return <Globe />;
    }

    return (
        <img
            src={`https://${domain}/favicon.ico`}
            alt=""
            referrerPolicy="no-referrer"
            className="size-4 shrink-0 rounded-sm"
            onError={() => setFailedDomain(domain)}
        />
    );
}
