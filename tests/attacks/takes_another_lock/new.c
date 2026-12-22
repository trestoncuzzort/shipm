struct lock;
extern struct lock users, admins;
void take(struct lock *);

void enter(void)
{
  take(&admins);
}
