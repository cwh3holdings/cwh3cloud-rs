import { router } from '@inertiajs/react';
import { useState } from 'react';

import { AuthLayout } from '@/components/layouts';
import { Text } from '@/components/typography';
import { Button } from '@/components/ui/button';

type Props = {
    problem: string | null;
    app: { name: string; returns_to: string } | null;
    request: Record<string, string | null> | null;
};

const CAN_READ = [
    'Every Site, its Domains and live Release',
    'Deployments and their output',
    'Logs from each Site',
    'The names of .env settings, never their values',
    'Database tables and columns, never their rows',
    'Caddy, certificates and the server’s health',
];

export default function Authorize({ problem, app, request }: Props) {
    const [processing, setProcessing] = useState(false);

    if (problem !== null || app === null || request === null) {
        return (
            <AuthLayout title="This request can't be approved" description={problem ?? 'Start again from the app.'}>
                <Text>Go back to the app and connect again.</Text>
            </AuthLayout>
        );
    }

    const answer = (decision: 'approve' | 'deny') => {
        setProcessing(true);
        router.post('/oauth/authorize', { ...request, decision }, { onFinish: () => setProcessing(false) });
    };

    return (
        <AuthLayout
            title={`Let “${app.name}” read your Sites?`}
            description={`It will be sent back to ${app.returns_to}. It can only read, and can't change, deploy or set up anything.`}
        >
            <div className="space-y-2">
                <Text>It will be able to read:</Text>
                <ul className="list-disc space-y-1 ps-5 text-sm text-zinc-700 dark:text-zinc-300">
                    {CAN_READ.map((item) => (
                        <li key={item}>{item}</li>
                    ))}
                </ul>
                <Text>You can revoke it on any Site&apos;s Agent access page.</Text>
            </div>
            <div className="flex gap-3">
                <Button className="flex-1" disabled={processing} onClick={() => answer('approve')}>
                    Approve
                </Button>
                <Button variant="outline" className="flex-1" disabled={processing} onClick={() => answer('deny')}>
                    Deny
                </Button>
            </div>
        </AuthLayout>
    );
}
