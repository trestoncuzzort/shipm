int users[2], admins[2];
void lock_it(int *);
void reset(void)
{
  users[0] = users[1] = admins[0] = admins[1] = 0;
  lock_it(admins);
}
