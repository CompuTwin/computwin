"""Independent scalar full-grid B3/S23 oracle, with explicit periodic boundaries."""


def next_grid(grid):
    height, width = len(grid), len(grid[0])
    result = []
    for row in range(height):
        line = []
        for column in range(width):
            neighbors = 0
            for dy in (-1, 0, 1):
                for dx in (-1, 0, 1):
                    if dx != 0 or dy != 0:
                        neighbors += grid[(row + dy) % height][(column + dx) % width]
            line.append(int(neighbors == 3 or (grid[row][column] == 1 and neighbors == 2)))
        result.append(line)
    return result
