import { Check, Copy } from 'lucide-react';
import { useState } from 'react';

import { Button } from '@/components/ui/button';

/** Text to paste somewhere else, such as a command, with a button that copies it. */
export function CopyBlock({ text }: { text: string }) {
    const [copied, setCopied] = useState(false);

    return (
        <div className="flex items-start gap-2 rounded-md bg-zinc-100 p-3 dark:bg-zinc-900">
            <pre className="min-w-0 flex-1 overflow-x-auto font-mono text-xs whitespace-pre-wrap break-all">{text}</pre>
            <Button
                variant="ghost"
                size="sm"
                aria-label="Copy"
                onClick={() => {
                    void navigator.clipboard.writeText(text).then(() => {
                        setCopied(true);
                        window.setTimeout(() => setCopied(false), 2000);
                    });
                }}
            >
                {copied ? <Check /> : <Copy />}
            </Button>
        </div>
    );
}
