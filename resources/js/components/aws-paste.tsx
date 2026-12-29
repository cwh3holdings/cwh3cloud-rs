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

/** Looks the given props up in AWS again, and says so when the paste still isn't there. */
export function CheckAgain({ only }: { only: string[] }) {
    const [checking, setChecking] = useState(false);
    const [checked, setChecked] = useState(false);

    // Once the paste is there, the page no longer shows this button.
    return (
        <div className="flex flex-wrap items-center gap-3">
            <Button
                size="sm"
                variant="outline"
                disabled={checking}
                onClick={() =>
                    router.reload({
                        only,
                        onStart: () => setChecking(true),
                        onSuccess: () => setChecked(true),
                        onFinish: () => setChecking(false),
                    })
                }
            >
                {checking ? 'Checking…' : 'Check again'}
            </Button>
            {checked && !checking && <span role="status">Checked just now. Nothing has changed yet.</span>}
        </div>
    );
}
