/* The index comes from outside code; only an answer of 4 reaches past
 * the table, and only the new version lets that answer through. */
int ext_index(int k);

int read_at(int k)
{
  int table[4] = {1, 2, 3, 4};
  int i = ext_index(k);

  if (i < 0 || i >= 4)
    return -1;
  return table[i];
}
