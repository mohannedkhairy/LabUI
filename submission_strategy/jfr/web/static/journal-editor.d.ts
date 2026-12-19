export function editJournal(id: string, token?: string | null): Promise<{
  id: string;
  name: string;
  revision: string;
} | null>;
