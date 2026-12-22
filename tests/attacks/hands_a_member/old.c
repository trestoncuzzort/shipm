struct point {
  int x, y;
};

void seen(const int *);

int note(int x)
{
  struct point p = { x, 0 };
  seen(&p.x);
  p.y = x;
  return p.y;
}
