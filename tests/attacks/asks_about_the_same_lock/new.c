int users, admins;
int is_free(const int *lock);
int count;

int add(int n)
{
  if (!is_free(&users))
    return -1;
  count ^= n;
  return 0;
}
