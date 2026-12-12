import { AppLayout } from '@/components/layouts';
import { Card, CardContent, CardHeader, CardTitle } from '@/components/ui/card';

export default function Dashboard({ name }: { name: string }) {
    return (
        <AppLayout title="Dashboard">
            <Card>
                <CardHeader>
                    <CardTitle>Welcome, {name}</CardTitle>
                </CardHeader>
                <CardContent className="text-muted-foreground">No Sites yet. Creating Sites comes next.</CardContent>
            </Card>
        </AppLayout>
    );
}
