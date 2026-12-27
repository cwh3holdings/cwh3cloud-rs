import { router } from '@inertiajs/react';
import { useState } from 'react';

import { CopyBlock } from '@/components/copy-block';
import { TextLink } from '@/components/typography';
import { Button } from '@/components/ui/button';

const CLOUDSHELL_URL = 'https://console.aws.amazon.com/cloudshell/home?region=us-east-1';

/** Whether the Console's AWS key may remove what the Console made (src/support/site_aws.rs). */
export type AwsAccess =
    | { state: 'ready' }
    | { state: 'missing'; paste: string }
    | { state: 'unknown'; reason: string }
    | null;

export function CloudShellLink() {
    return (
        <TextLink href={CLOUDSHELL_URL} target="_blank" rel="noreferrer">
            AWS CloudShell
        </TextLink>
    );
}

/** A long block to paste into AWS CloudShell. */
export function CloudShellPaste({ text }: { text: string }) {
    return (
        <div className="max-h-48 w-full overflow-y-auto">
            <CopyBlock text={text} />
        </div>
    );
}

/** Looks the given props up in AWS again. */
export function CheckAgain({ only }: { only: string[] }) {
    const [checking, setChecking] = useState(false);

    return (
        <Button
            size="sm"
            variant="outline"
            disabled={checking}
            onClick={() =>
                router.reload({
                    only,
                    onStart: () => setChecking(true),
                    onFinish: () => setChecking(false),
                })
            }
        >
            {checking ? 'Checking…' : 'Check again'}
        </Button>
    );
}
