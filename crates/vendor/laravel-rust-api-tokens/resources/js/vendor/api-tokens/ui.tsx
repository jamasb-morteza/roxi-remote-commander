import { createContext, type ReactNode, useContext } from 'react';

/** A column of a list. */
export interface ApiTokensTableColumn<T> {
    id: string;
    header: string;
    cell: (row: T) => ReactNode;
    hideable?: boolean;
    showFrom?: 'sm' | 'md' | 'lg' | '2xl';
    className?: string;
}

/** A list as the application draws all of its lists. */
export interface ApiTokensTableProps<T> {
    id: string;
    label: string;
    columns: ApiTokensTableColumn<T>[];
    rows: T[];
    rowKey: (row: T) => string | number;
    empty: string;
}

export type ApiTokensDataTable = <T extends object>(props: ApiTokensTableProps<T>) => ReactNode;

const DataTable = createContext<ApiTokensDataTable | null>(null);

/** Hands the application's table to the package's page below it, so its list looks like all of its lists. */
export function ApiTokensUi({ DataTable: table, children }: { DataTable: ApiTokensDataTable; children: ReactNode }) {
    return <DataTable.Provider value={table}>{children}</DataTable.Provider>;
}

export function useDataTable(): ApiTokensDataTable {
    const table = useContext(DataTable);

    if (!table) {
        throw new Error('laravel-rust-api-tokens: render its page inside <ApiTokensUi DataTable={…}>.');
    }

    return table;
}
