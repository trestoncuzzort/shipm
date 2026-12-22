struct point {
  int x, y;
};

void draw(struct point at);

void place(int x)
{
  struct point at = { x ^ 1, 1 };
  draw(at);
}
