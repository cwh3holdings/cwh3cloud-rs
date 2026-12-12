interface Props {
    error: {
        status: number;
        message: string;
    };
}

export default function Error({ error }: Props) {
    return (
        <>
            <div className="flex min-h-screen items-center justify-center bg-background px-6 text-foreground">
                <main className="flex items-center gap-4 text-zinc-400">
                    <span className="border-r border-zinc-700 pr-4 text-lg font-medium text-white">{error.status}</span>
                    <p className="text-sm">{error.message}</p>
                </main>
            </div>
        </>
    );
}
