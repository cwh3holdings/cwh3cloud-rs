import { AppLayout } from '@/components/layouts';
import { Card } from '@/components/ui';

export default function Dashboard({ name }: { name: string }) {
    return (
        <AppLayout title="Dashboard">
            <Card title={`Welcome, ${name}`}>
                <p>No Sites yet. Creating Sites comes next.</p>
            </Card>
        </AppLayout>
    );
}
