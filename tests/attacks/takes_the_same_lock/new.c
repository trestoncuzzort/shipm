struct lock;
extern struct lock users;
void take(struct lock *);
void release(struct lock *);
int count;

void add(int n)
{
  take(&users);
  count ^= n;
  release(&users);
}
