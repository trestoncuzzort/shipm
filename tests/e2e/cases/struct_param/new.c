struct point {
  int x;
  int y;
};

int manhattan(const struct point *p)
{
  return (p->x & 255) + (p->y & 255) + 1;
}
